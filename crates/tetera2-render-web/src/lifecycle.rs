//! The worker's lifecycle: a canvas started, resized, lost and stopped, and its frames. This is the
//! message loop's logic without its platform, so its tests run natively. `worker.rs` hands it each
//! message, runs the starts it asks for, which are asynchronous, asks for the animation frames it
//! wants, and posts the messages it answers with.
//!
//! **Frames are drawn on demand** (tetera2's ADR-0001, decision 2): only when something changed
//! since the last, in the next animation frame, which the changes before it share. A start, a
//! resize to another size, and each change to what's drawn, which `worker.rs` reports, are
//! changes. While nothing changes, nothing is drawn.

use std::mem;

use tetera2_render::{Size, World};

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
    /// Draws `world` at `size`, configuring the canvas first if its size has changed. The surface
    /// tells the page what the frame drew once the GPU has finished it.
    fn draw(&mut self, size: Size, world: &World) -> Result<(), String>;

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
    /// Whether something changed since the last frame was drawn.
    stale: bool,
    /// Whether an animation frame is asked for, and hasn't come yet.
    asked: bool,
}

impl<S: Surface> Default for Lifecycle<S> {
    fn default() -> Self {
        Lifecycle {
            attempt: 0,
            state: State::Waiting,
            stale: false,
            asked: false,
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
            ToRenderer::Resize(new) => {
                match &mut self.state {
                    State::Starting { size } => *size = new,
                    State::Drawing { size, .. } if *size != new => {
                        *size = new;
                        self.stale = true;
                    }
                    State::Drawing { .. } | State::Waiting | State::Stopped => {}
                }
                (None, vec![])
            }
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
                self.stale = true;
                vec![FromRenderer::Started]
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

    /// Whether the surface of start `attempt` is the one drawing: a frame it finishes is told of
    /// only then.
    pub fn draws(&self, attempt: Attempt) -> bool {
        attempt == self.attempt && matches!(self.state, State::Drawing { .. })
    }

    /// What's drawn has changed: the scene's meshes, or what the GPU has of them.
    pub fn changed(&mut self) {
        self.stale = true;
    }

    /// Whether to ask for an animation frame now: when a surface draws, something has changed,
    /// and none is asked for already.
    pub fn ask(&mut self) -> bool {
        let wanted = self.stale && !self.asked && matches!(self.state, State::Drawing { .. });
        self.asked |= wanted;
        wanted
    }

    /// The animation frame asked for has come: `world` is drawn if something changed.
    pub fn frame(&mut self, world: &World) -> Vec<FromRenderer> {
        self.asked = false;
        let State::Drawing { surface, size } = &mut self.state else {
            return vec![];
        };
        if !mem::take(&mut self.stale) {
            return vec![];
        }
        match surface.draw(*size, world) {
            Ok(()) => vec![],
            Err(message) => vec![FromRenderer::Error { message }],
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
        fn draw(&mut self, size: Size, _: &World) -> Result<(), String> {
            let drawn = size.clamped(1000);
            self.log.borrow_mut().push(format!(
                "{} draws {}x{}",
                self.name, drawn.width, drawn.height
            ));
            if self.fails {
                return Err(format!("{} can't draw", self.name));
            }
            Ok(())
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

        /// Starts a surface named `name`, at `at`, and draws its first frame.
        fn drawing(&mut self, name: &'static str, at: Size) -> Attempt {
            let attempt = self.start(name, at);
            let posted = self.lifecycle.started(attempt, Ok(self.surface(name)));
            assert_eq!(posted, [FromRenderer::Started]);
            assert_eq!(self.frame(), []);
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

        /// Asks for an animation frame, which must be wanted, and draws it.
        fn frame(&mut self) -> Vec<FromRenderer> {
            assert!(self.lifecycle.ask(), "a frame is wanted");
            self.lifecycle.frame(&World::default())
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
        assert!(!t.lifecycle.ask(), "nothing draws yet");

        let posted = t.lifecycle.started(attempt, Ok(t.surface("canvas")));

        assert_eq!(posted, [FromRenderer::Started]);
        assert_eq!(
            t.log(),
            [] as [String; 0],
            "drawn in the next animation frame"
        );
        assert_eq!(t.frame(), []);
        assert_eq!(t.log(), ["canvas draws 640x480"]);
    }

    #[test]
    fn a_resize_draws_again_at_the_new_size() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));
        t.log();

        assert_eq!(t.resize(size(800, 600)), []);

        assert_eq!(t.frame(), []);
        assert_eq!(t.log(), ["canvas draws 800x600"]);
    }

    #[test]
    fn a_frame_has_the_size_the_device_could_draw() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));
        t.log();

        t.resize(size(5000, 600));

        t.frame();
        assert_eq!(t.log(), ["canvas draws 1000x600"]);
    }

    #[test]
    fn nothing_is_drawn_while_nothing_changes() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));
        t.log();

        assert!(!t.lifecycle.ask());
        t.resize(size(300, 150));
        assert!(
            !t.lifecycle.ask(),
            "a resize to the size drawn changes nothing"
        );
        // An animation frame that comes anyway draws nothing.
        assert_eq!(t.lifecycle.frame(&World::default()), []);
        assert_eq!(t.log(), [] as [String; 0]);
    }

    #[test]
    fn the_changes_before_a_frame_share_it() {
        let mut t = Test::new();
        t.drawing("canvas", size(300, 150));
        t.log();

        t.lifecycle.changed();
        assert!(t.lifecycle.ask());
        t.lifecycle.changed();
        t.resize(size(400, 200));
        assert!(!t.lifecycle.ask(), "the frame asked for is enough");

        assert_eq!(t.lifecycle.frame(&World::default()), []);
        assert_eq!(t.log(), ["canvas draws 400x200"]);
        assert!(!t.lifecycle.ask());

        // A change after it asks for another.
        t.lifecycle.changed();
        t.frame();
        assert_eq!(t.log(), ["canvas draws 400x200"]);
    }

    #[test]
    fn a_failed_start_is_reported_and_nothing_draws_until_the_next() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));

        let posted = t.lifecycle.started(attempt, Err("no adapter".to_owned()));

        let message = "no adapter".to_owned();
        assert_eq!(posted, [FromRenderer::Error { message }]);
        assert_eq!(t.resize(size(800, 600)), []);
        t.lifecycle.changed();
        assert!(!t.lifecycle.ask());
        t.drawing("second", size(800, 600));
    }

    #[test]
    fn a_frame_that_fails_is_reported_and_the_next_change_tries_again() {
        let mut t = Test::new();
        let attempt = t.start("canvas", size(300, 150));
        let failing = Fake {
            fails: true,
            ..t.surface("canvas")
        };
        assert_eq!(
            t.lifecycle.started(attempt, Ok(failing)),
            [FromRenderer::Started]
        );

        let error = || FromRenderer::Error {
            message: "canvas can't draw".to_owned(),
        };
        assert_eq!(t.frame(), [error()]);
        t.resize(size(800, 600));
        assert_eq!(t.frame(), [error()]);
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

        assert_eq!(posted, [FromRenderer::Started]);
        t.frame();
        assert_eq!(t.log(), ["first destroyed", "second draws 300x150"]);
    }

    #[test]
    fn a_lost_device_is_reported_once_and_nothing_draws_until_a_fresh_canvas() {
        let mut t = Test::new();
        let attempt = t.drawing("first", size(300, 150));
        t.lifecycle.changed();
        assert!(t.lifecycle.ask());
        t.log();

        let posted = t.lifecycle.lost(attempt, "GPU process crashed".to_owned());

        let message = "GPU process crashed".to_owned();
        assert_eq!(posted, [FromRenderer::DeviceLost { message }]);
        assert_eq!(t.log(), ["first destroyed"]);
        assert_eq!(t.resize(size(800, 600)), []);
        assert_eq!(t.lifecycle.lost(attempt, "again".to_owned()), []);
        assert_eq!(t.lifecycle.frame(&World::default()), []);
        assert_eq!(
            t.log(),
            [] as [String; 0],
            "the frame asked for finds nothing"
        );

        t.drawing("fresh", size(800, 600));
        assert_eq!(t.log(), ["fresh draws 800x600"]);
    }

    #[test]
    fn a_frame_asked_for_before_a_new_surface_draws_on_it() {
        let mut t = Test::new();
        let first = t.drawing("first", size(300, 150));
        t.lifecycle.changed();
        assert!(t.lifecycle.ask());
        t.lifecycle.lost(first, "lost".to_owned());
        let second = t.start("second", size(300, 150));
        t.lifecycle.started(second, Ok(t.surface("second")));
        t.log();

        assert!(!t.lifecycle.ask(), "the frame asked for is still to come");
        t.lifecycle.frame(&World::default());

        assert_eq!(t.log(), ["second draws 300x150"]);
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
        t.lifecycle.changed();
        assert!(!t.lifecycle.ask());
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
        assert!(!t.lifecycle.draws(attempt));
        t.lifecycle.started(attempt, Ok(t.surface("first")));
        let drawing = t.lifecycle.drawing().map(|surface| surface.name);
        assert_eq!(drawing, Some("first"));
        assert!(t.lifecycle.draws(attempt));

        t.lifecycle.lost(attempt, "lost".to_owned());
        assert!(t.lifecycle.drawing().is_none(), "its device is lost");
        assert!(!t.lifecycle.draws(attempt));
        let second = t.drawing("second", size(300, 150));
        assert!(t.lifecycle.draws(second) && !t.lifecycle.draws(attempt));
        t.stop();
        assert!(t.lifecycle.drawing().is_none(), "it has stopped");
        assert!(!t.lifecycle.draws(second));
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
