//! The worker's lifecycle: a canvas started, resized, lost and stopped. This is the message loop's
//! logic without its platform, so its tests run natively. `worker.rs` hands it each message, runs
//! the starts it asks for, which are asynchronous, and posts the messages it answers with.

use std::mem;

use tetera2_render::Size;

use crate::messages::{FromRenderer, ToRenderer};

/// A start's number. A device's callbacks and a start's result carry it, so that those of a start
/// that a later start or a stop has replaced are ignored.
pub type Attempt = u64;

/// A start for the worker to run: open the GPU on `canvas`, then give the result to
/// [`Lifecycle::started`] with the same `attempt`.
#[derive(Debug)]
pub struct Start<C> {
    /// The start's number.
    pub attempt: Attempt,
    /// The canvas to draw on.
    pub canvas: C,
}

/// A started surface: the GPU's device, drawing on a canvas.
pub trait Surface {
    /// Draws a frame at `size`, configuring the canvas first if its size has changed. Returns the
    /// size drawn, which the device may have had to make smaller.
    fn draw(&mut self, size: Size) -> Result<Size, String>;

    /// Gives up the device now, rather than when the garbage collector gets to it.
    fn destroy(self);
}

enum State<S> {
    /// No canvas yet, or none that can draw: the first start, or a fresh canvas, is awaited.
    Waiting,
    /// A start is running. Resizes meanwhile change the size it will draw at.
    Starting {
        size: Size,
    },
    Drawing {
        surface: S,
        size: Size,
    },
    Stopped,
}

/// The worker's state, and what each message does to it.
pub struct Lifecycle<S> {
    attempt: Attempt,
    state: State<S>,
}

impl<S: Surface> Default for Lifecycle<S> {
    fn default() -> Self {
        Lifecycle {
            attempt: 0,
            state: State::Waiting,
        }
    }
}

impl<S: Surface> Lifecycle<S> {
    /// A message from the page: the start to run, if it asks for one, and the messages to post.
    pub fn message<C>(&mut self, message: ToRenderer<C>) -> (Option<Start<C>>, Vec<FromRenderer>) {
        match message {
            ToRenderer::Start { canvas, size } => {
                if matches!(self.state, State::Stopped) {
                    let message = "The renderer has stopped, so it can't start again".to_owned();
                    return (None, vec![FromRenderer::Error { message }]);
                }
                // A new canvas replaces the old one, and any start still running for it.
                self.give_up();
                self.attempt += 1;
                self.state = State::Starting { size };
                let start = Start {
                    attempt: self.attempt,
                    canvas,
                };
                (Some(start), vec![])
            }
            ToRenderer::Resize(new) => match &mut self.state {
                State::Starting { size } => {
                    *size = new;
                    (None, vec![])
                }
                State::Drawing { size, .. } => {
                    *size = new;
                    (None, vec![self.draw()])
                }
                State::Waiting | State::Stopped => (None, vec![]),
            },
            ToRenderer::Stop => {
                self.give_up();
                self.state = State::Stopped;
                (None, vec![FromRenderer::Stopped])
            }
            // The subscription's, which `worker.rs` gives it.
            ToRenderer::Connect(_) => (None, vec![]),
        }
    }

    /// A start has finished. A surface from a start that has been replaced is given up.
    pub fn started(&mut self, attempt: Attempt, result: Result<S, String>) -> Vec<FromRenderer> {
        let size = match self.state {
            State::Starting { size } if attempt == self.attempt => size,
            _ => {
                if let Ok(surface) = result {
                    surface.destroy();
                }
                return vec![];
            }
        };
        match result {
            Ok(surface) => {
                self.state = State::Drawing { surface, size };
                vec![FromRenderer::Started, self.draw()]
            }
            Err(message) => {
                self.state = State::Waiting;
                vec![FromRenderer::Error { message }]
            }
        }
    }

    /// The device of a start was lost. Only the one drawing counts: a device the worker gave up
    /// itself is lost too, as it's destroyed.
    pub fn lost(&mut self, attempt: Attempt, message: String) -> Vec<FromRenderer> {
        if attempt != self.attempt || !matches!(self.state, State::Drawing { .. }) {
            return vec![];
        }
        self.give_up();
        vec![FromRenderer::DeviceLost { message }]
    }

    /// The surface drawing, if one is. Its device holds the GPU's cache, which goes with it.
    pub fn drawing(&mut self) -> Option<&mut S> {
        match &mut self.state {
            State::Drawing { surface, .. } => Some(surface),
            State::Waiting | State::Starting { .. } | State::Stopped => None,
        }
    }

    /// The device of a start reported an error that no code was waiting for: a validation error,
    /// say. Only the one drawing counts.
    pub fn gpu_error(&self, attempt: Attempt, message: String) -> Vec<FromRenderer> {
        if attempt != self.attempt || !matches!(self.state, State::Drawing { .. }) {
            return vec![];
        }
        vec![FromRenderer::Error { message }]
    }

    fn draw(&mut self) -> FromRenderer {
        let State::Drawing { surface, size } = &mut self.state else {
            unreachable!("only a surface that's drawing draws");
        };
        match surface.draw(*size) {
            Ok(drawn) => FromRenderer::Frame {
                width: drawn.width,
                height: drawn.height,
            },
            Err(message) => FromRenderer::Error { message },
        }
    }

    /// Destroys the surface, if one is drawing, and waits for a canvas. A start still running is
    /// left to finish: its result will find that it was replaced.
    fn give_up(&mut self) {
        if let State::Drawing { surface, .. } = mem::replace(&mut self.state, State::Waiting) {
            surface.destroy();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// What the fake surfaces did, in order.
    type Log = Rc<RefCell<Vec<String>>>;

    /// A surface that logs what it's asked to do, and draws at most 1,000 pixels a side.
    struct Fake {
        name: &'static str,
        log: Log,
        fails: bool,
    }

    impl Surface for Fake {
        fn draw(&mut self, size: Size) -> Result<Size, String> {
            let drawn = size.clamped(1000);
            self.log.borrow_mut().push(format!(
                "{} draws {}x{}",
                self.name, drawn.width, drawn.height
            ));
            if self.fails {
                return Err(format!("{} can't draw", self.name));
            }
            Ok(drawn)
        }

        fn destroy(self) {
            self.log
                .borrow_mut()
                .push(format!("{} destroyed", self.name));
        }
    }

    struct Test {
        lifecycle: Lifecycle<Fake>,
        log: Log,
    }

    fn size(width: u32, height: u32) -> Size {
        Size {
            width,
            height,
            device_pixel_ratio: 1.0,
        }
    }

    fn frame(width: u32, height: u32) -> FromRenderer {
        FromRenderer::Frame { width, height }
    }

    impl Test {
        fn new() -> Test {
            Test {
                lifecycle: Lifecycle::default(),
                log: Log::default(),
            }
        }

        fn surface(&self, name: &'static str) -> Fake {
            Fake {
                name,
                log: self.log.clone(),
                fails: false,
            }
        }

        /// Sends `start` with a canvas named `canvas`, and returns the start's number.
        fn start(&mut self, canvas: &'static str, at: Size) -> Attempt {
            let (start, posted) = self
                .lifecycle
                .message(ToRenderer::Start { canvas, size: at });
            assert_eq!(posted, []);
            let start = start.expect("a start is asked for");
            assert_eq!(start.canvas, canvas);
            start.attempt
        }

        /// Starts a surface named `name`, at `at`, and checks that it draws.
        fn drawing(&mut self, name: &'static str, at: Size) -> Attempt {
            let attempt = self.start(name, at);
            let posted = self.lifecycle.started(attempt, Ok(self.surface(name)));
            assert_eq!(posted, [FromRenderer::Started, frame(at.width, at.height)]);
            attempt
        }

        fn resize(&mut self, to: Size) -> Vec<FromRenderer> {
            let (start, posted) = self.lifecycle.message(ToRenderer::<&str>::Resize(to));
            assert!(start.is_none());
            posted
        }

        fn stop(&mut self) -> Vec<FromRenderer> {
            let (start, posted) = self.lifecycle.message(ToRenderer::<&str>::Stop);
            assert!(start.is_none());
            posted
        }

        fn log(&self) -> Vec<String> {
            self.log.take()
        }
    }

    #[test]
    fn a_start_draws_at_the_size_the_canvas_had_when_it_finished() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));
        assert_eq!(t.resize(size(640, 480)), []);

        let posted = t.lifecycle.started(attempt, Ok(t.surface("canvas")));

        assert_eq!(posted, [FromRenderer::Started, frame(640, 480)]);
        assert_eq!(t.log(), ["canvas draws 640x480"]);
    }

    #[test]
    fn a_resize_draws_again_at_the_new_size() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));
        t.log();

        assert_eq!(t.resize(size(800, 600)), [frame(800, 600)]);
        assert_eq!(t.log(), ["canvas draws 800x600"]);
    }

    #[test]
    fn a_frame_has_the_size_the_device_could_draw() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));

        assert_eq!(t.resize(size(5000, 600)), [frame(1000, 600)]);
    }

    #[test]
    fn a_failed_start_is_reported_and_nothing_draws_until_the_next() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));

        let posted = t.lifecycle.started(attempt, Err("no adapter".to_owned()));

        let message = "no adapter".to_owned();
        assert_eq!(posted, [FromRenderer::Error { message }]);
        assert_eq!(t.resize(size(800, 600)), []);
        t.drawing("second", size(800, 600));
    }

    #[test]
    fn a_frame_that_fails_is_reported_and_the_next_resize_tries_again() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));
        let failing = Fake {
            fails: true,
            ..t.surface("canvas")
        };

        let posted = t.lifecycle.started(attempt, Ok(failing));

        let error = FromRenderer::Error {
            message: "canvas can't draw".to_owned(),
        };
        assert_eq!(posted, [FromRenderer::Started, error]);
        let error = FromRenderer::Error {
            message: "canvas can't draw".to_owned(),
        };
        assert_eq!(t.resize(size(800, 600)), [error]);
        assert_eq!(t.log(), ["canvas draws 300x150", "canvas draws 800x600"]);
    }

    #[test]
    fn a_new_canvas_replaces_the_one_drawing() {
        let mut t = Test::new();
        t.drawing("first", size(300, 150));
        t.log();

        t.drawing("second", size(300, 150));

        assert_eq!(t.log(), ["first destroyed", "second draws 300x150"]);
    }

    #[test]
    fn a_start_that_was_replaced_before_it_finished_is_given_up() {
        let mut t = Test::new();
        let first = t.start("first", size(300, 150));
        let second = t.start("second", size(300, 150));

        assert_eq!(t.lifecycle.started(first, Ok(t.surface("first"))), []);
        let posted = t.lifecycle.started(second, Ok(t.surface("second")));

        assert_eq!(posted, [FromRenderer::Started, frame(300, 150)]);
        assert_eq!(t.log(), ["first destroyed", "second draws 300x150"]);
    }

    #[test]
    fn a_lost_device_is_reported_once_and_nothing_draws_until_a_fresh_canvas() {
        let mut t = Test::new();
        let attempt = t.drawing("first", size(300, 150));
        t.log();

        let posted = t.lifecycle.lost(attempt, "GPU process crashed".to_owned());

        let message = "GPU process crashed".to_owned();
        assert_eq!(posted, [FromRenderer::DeviceLost { message }]);
        assert_eq!(t.log(), ["first destroyed"]);
        assert_eq!(t.resize(size(800, 600)), []);
        assert_eq!(t.lifecycle.lost(attempt, "again".to_owned()), []);

        t.drawing("fresh", size(800, 600));
    }

    #[test]
    fn a_device_given_up_for_a_new_canvas_is_lost_quietly() {
        let mut t = Test::new();
        let first = t.drawing("first", size(300, 150));
        let second = t.drawing("second", size(300, 150));

        assert_eq!(t.lifecycle.lost(first, "destroyed".to_owned()), []);
        assert_eq!(t.lifecycle.gpu_error(first, "late".to_owned()), []);
        let message = "invalid".to_owned();
        assert_eq!(
            t.lifecycle.gpu_error(second, message.clone()),
            [FromRenderer::Error { message }]
        );
    }

    #[test]
    fn a_stop_gives_up_the_device_and_says_so() {
        let mut t = Test::new();
        let attempt = t.drawing("canvas", size(300, 150));
        t.log();

        assert_eq!(t.stop(), [FromRenderer::Stopped]);

        assert_eq!(t.log(), ["canvas destroyed"]);
        assert_eq!(t.lifecycle.lost(attempt, "destroyed".to_owned()), []);
        assert_eq!(t.resize(size(800, 600)), []);
    }

    #[test]
    fn a_start_that_finishes_after_a_stop_is_given_up() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));
        assert_eq!(t.stop(), [FromRenderer::Stopped]);

        assert_eq!(t.lifecycle.started(attempt, Ok(t.surface("canvas"))), []);

        assert_eq!(t.log(), ["canvas destroyed"]);
    }

    #[test]
    fn only_a_surface_that_draws_is_the_one_drawing() {
        let mut t = Test::new();
        let attempt = t.start("first", size(300, 150));
        assert!(t.lifecycle.drawing().is_none(), "it's starting");
        t.lifecycle.started(attempt, Ok(t.surface("first")));
        let drawing = t.lifecycle.drawing().map(|surface| surface.name);
        assert_eq!(drawing, Some("first"));

        t.lifecycle.lost(attempt, "lost".to_owned());
        assert!(t.lifecycle.drawing().is_none(), "its device is lost");
        t.drawing("second", size(300, 150));
        t.stop();
        assert!(t.lifecycle.drawing().is_none(), "it has stopped");
    }

    #[test]
    fn nothing_starts_after_a_stop() {
        let mut t = Test::new();
        t.stop();

        let (start, posted) = t.lifecycle.message(ToRenderer::Start {
            canvas: "canvas",
            size: size(300, 150),
        });

        assert!(start.is_none());
        assert!(matches!(&posted[..], [FromRenderer::Error { .. }]));
    }
}
