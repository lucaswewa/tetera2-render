//! The platform of the subscription and of the chunk fetcher, in the worker: their WebSockets, the
//! snapshots' fetches and the pauses. Each event goes to the logic it's for (`subscription.rs`,
//! `fetcher.rs`), and what that asks for is done here.
//!
//! - **One handler of each kind serves every socket,** and finds the socket by the event's
//!   target, so that nothing is made, or leaked, a socket. A socket given up loses its handlers,
//!   so that its events never come back.
//! - **The data socket's binary messages come as array buffers,** whole, rather than blobs to read.
//! - **What each batch of changes did goes to the world drawn and to the fetcher,** with the scene
//!   it made, so that the fetcher fetches what the scene's meshes need. Its uploads and releases
//!   go to the GPU drawing, and the mesh frames it keeps and lets go to the world.
//! - **A fetch carries the token as a bearer token,** as a page's `fetch` can.
//! - **A pause is a timeout** whose callback frees itself once it's called.

use std::cell::RefCell;
use std::time::Duration;

use js_sys::Uint8Array;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{Closure, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    BinaryType, CloseEvent, Event, Headers, MessageEvent, Request, RequestInit, Response, WebSocket,
};

use crate::fetcher::{self, Fetcher};
use crate::messages::FromRenderer;
use crate::subscription::{self, Core, Subscription};
use crate::worker::{self, post, scope};

/// The code of a connection lost without a close, which a browser gives such a socket.
const ABNORMAL: u16 = 1006;

thread_local! {
    /// The subscription, the fetcher, and their sockets. A worker has one thread, so their
    /// events reach them here.
    static FOLLOWING: RefCell<Following> = RefCell::new(Following::default());
    /// The handlers every socket shares.
    static HANDLERS: Handlers = Handlers::new();
}

#[derive(Default)]
struct Following {
    subscription: Subscription,
    fetcher: Fetcher,
    /// The sockets open: whose each is, its number, and it.
    sockets: Vec<(Owner, u64, WebSocket)>,
}

/// Whose a socket is. Each numbers its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Subscription,
    Fetcher,
}

/// Follows `core`'s scene, and fetches its chunks, in place of the core before.
pub fn connect(core: Core) {
    run_subscription(|subscription| subscription.connect(core.clone()));
    run_fetcher(|fetcher| fetcher.connect(core));
}

/// Stops following the core.
pub fn stop() {
    run_subscription(Subscription::stop);
    run_fetcher(Fetcher::stop);
}

/// A device draws, which the fetcher's clusters go to, or none does.
pub fn device(ready: bool) {
    run_fetcher(|fetcher| fetcher.device(ready));
}

/// Gives the subscription an event, then does what it asks.
fn run_subscription(event: impl FnOnce(&mut Subscription) -> Vec<subscription::Effect>) {
    let effects = FOLLOWING.with_borrow_mut(|following| event(&mut following.subscription));
    effects.into_iter().for_each(perform_subscription);
}

/// Gives the fetcher an event, then does what it asks.
fn run_fetcher(event: impl FnOnce(&mut Fetcher) -> Vec<fetcher::Effect>) {
    let effects = FOLLOWING.with_borrow_mut(|following| event(&mut following.fetcher));
    effects.into_iter().for_each(perform_fetcher);
}

fn perform_subscription(effect: subscription::Effect) {
    use subscription::Effect;
    match effect {
        Effect::Open { socket, url } => open(Owner::Subscription, socket, &url),
        Effect::Send { socket, text } => {
            send(Owner::Subscription, socket, |open| {
                open.send_with_str(&text)
            });
        }
        Effect::Close { socket } => close(Owner::Subscription, socket),
        Effect::Fetch { fetch, url, token } => wasm_bindgen_futures::spawn_local(async move {
            let got = get(&url, token.as_deref()).await;
            run_subscription(|subscription| subscription.fetched(fetch, got));
        }),
        Effect::Wait { pause, after } => {
            wait(after, move || {
                run_subscription(|subscription| subscription.due(pause));
            });
        }
        Effect::Post(message) => {
            post(&message);
            if let FromRenderer::Scene { applied, .. } = &message {
                let effects = FOLLOWING.with_borrow_mut(|following| {
                    let scene = following.subscription.scene();
                    worker::follow(scene, applied);
                    following.fetcher.follow(scene, applied)
                });
                effects.into_iter().for_each(perform_fetcher);
            }
        }
    }
}

fn perform_fetcher(effect: fetcher::Effect) {
    use fetcher::Effect;
    match effect {
        Effect::Open { socket, url } => open(Owner::Fetcher, socket, &url),
        Effect::Text { socket, text } => {
            send(Owner::Fetcher, socket, |open| open.send_with_str(&text));
        }
        Effect::Binary { socket, frame } => {
            send(Owner::Fetcher, socket, |open| {
                open.send_with_u8_array(&frame)
            });
        }
        Effect::Close { socket } => close(Owner::Fetcher, socket),
        Effect::Wait { pause, after } => {
            wait(after, move || {
                run_fetcher(|fetcher| fetcher.due(pause));
            });
        }
        Effect::Upload { handle, contents } => worker::upload(handle, &contents),
        Effect::Release { handle } => worker::release(&handle),
        Effect::Keep { handle, mesh } => worker::keep(handle, mesh),
        Effect::LetGo { handle } => worker::let_go(&handle),
        Effect::Post(message) => post(&message),
    }
}

fn open(owner: Owner, socket: u64, url: &str) {
    match WebSocket::new(url) {
        Ok(opened) => {
            opened.set_binary_type(BinaryType::Arraybuffer);
            HANDLERS.with(|handlers| handlers.attach(&opened));
            FOLLOWING.with_borrow_mut(|following| following.sockets.push((owner, socket, opened)));
        }
        // An address the browser won't open a socket to: as a socket lost at once.
        Err(e) => closed(owner, socket, ABNORMAL, &describe(&e)),
    }
}

/// Sends on the socket, if it's open. A send fails only on a socket that's closing: its close
/// comes next.
fn send(owner: Owner, socket: u64, send: impl FnOnce(&WebSocket) -> Result<(), JsValue>) {
    let open = FOLLOWING.with_borrow(|following| {
        let mut sockets = following.sockets.iter();
        let found = sockets.find(|(whose, number, _)| (*whose, *number) == (owner, socket));
        found.map(|(_, _, open)| open.clone())
    });
    if let Some(open) = open {
        let _ = send(&open);
    }
}

fn close(owner: Owner, socket: u64) {
    let removed = FOLLOWING.with_borrow_mut(|following| {
        let at = following
            .sockets
            .iter()
            .position(|(whose, number, _)| (*whose, *number) == (owner, socket))?;
        Some(following.sockets.swap_remove(at).2)
    });
    if let Some(closed) = removed {
        detach(&closed);
        let _ = closed.close();
    }
}

/// Calls `due` once `after` has passed.
fn wait(after: Duration, due: impl FnOnce() + 'static) {
    let due = Closure::once_into_js(due);
    let millis = i32::try_from(after.as_millis()).unwrap_or(i32::MAX);
    let _ =
        scope().set_timeout_with_callback_and_timeout_and_arguments_0(due.unchecked_ref(), millis);
}

fn opened(owner: Owner, socket: u64) {
    match owner {
        Owner::Subscription => run_subscription(|subscription| subscription.opened(socket)),
        Owner::Fetcher => run_fetcher(|fetcher| fetcher.opened(socket)),
    }
}

fn received(owner: Owner, socket: u64, data: &JsValue) {
    match owner {
        Owner::Subscription => {
            // A binary message isn't the subscription's, and is read as nothing.
            let text = data.as_string().unwrap_or_default();
            run_subscription(|subscription| subscription.received(socket, &text));
        }
        Owner::Fetcher => {
            // A text message isn't a frame: its bytes, which no frame starts with, say so.
            let bytes = match data.as_string() {
                Some(text) => text.into_bytes(),
                None => Uint8Array::new(data).to_vec(),
            };
            run_fetcher(|fetcher| fetcher.received(socket, &bytes));
        }
    }
}

fn closed(owner: Owner, socket: u64, code: u16, reason: &str) {
    match owner {
        Owner::Subscription => {
            run_subscription(|subscription| subscription.closed(socket, code, reason));
        }
        Owner::Fetcher => run_fetcher(|fetcher| fetcher.closed(socket, code, reason)),
    }
}

/// Whose the socket that `event` is for is, and its number, if it's open: removed from those
/// open if the event is its close.
fn target(event: &Event, closes: bool) -> Option<(Owner, u64)> {
    let target: WebSocket = event.target()?.dyn_into().ok()?;
    FOLLOWING.with_borrow_mut(|following| {
        let at = following
            .sockets
            .iter()
            .position(|(_, _, open)| *open == target)?;
        let (owner, socket, _) = following.sockets[at];
        if closes {
            following.sockets.swap_remove(at);
        }
        Some((owner, socket))
    })
}

/// The handlers of the sockets' events.
struct Handlers {
    open: Closure<dyn Fn(Event)>,
    message: Closure<dyn Fn(MessageEvent)>,
    close: Closure<dyn Fn(CloseEvent)>,
}

impl Handlers {
    fn new() -> Handlers {
        Handlers {
            open: Closure::new(|event: Event| {
                if let Some((owner, socket)) = target(&event, false) {
                    opened(owner, socket);
                }
            }),
            message: Closure::new(|event: MessageEvent| {
                if let Some((owner, socket)) = target(&event, false) {
                    received(owner, socket, &event.data());
                }
            }),
            close: Closure::new(|event: CloseEvent| {
                if let Some((owner, socket)) = target(&event, true) {
                    closed(owner, socket, event.code(), &event.reason());
                }
            }),
        }
    }

    fn attach(&self, socket: &WebSocket) {
        socket.set_onopen(Some(self.open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(self.message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(self.close.as_ref().unchecked_ref()));
    }
}

fn detach(socket: &WebSocket) {
    socket.set_onopen(None);
    socket.set_onmessage(None);
    socket.set_onclose(None);
}

/// `GET url`, with `token` as a bearer token: the body of a `200`, or why there is none.
async fn get(url: &str, token: Option<&str>) -> Result<Vec<u8>, String> {
    let init = RequestInit::new();
    if let Some(token) = token {
        let headers = Headers::new().map_err(|e| describe(&e))?;
        headers
            .set("Authorization", &format!("Bearer {token}"))
            .map_err(|e| describe(&e))?;
        init.set_headers(&headers);
    }
    let request = Request::new_with_str_and_init(url, &init).map_err(|e| describe(&e))?;
    let response: Response = JsFuture::from(scope().fetch_with_request(&request))
        .await
        .map_err(|e| describe(&e))?
        .unchecked_into();
    if !response.ok() {
        return Err(format!("{} {}", response.status(), response.status_text()));
    }
    let body = response.array_buffer().map_err(|e| describe(&e))?;
    let body = JsFuture::from(body).await.map_err(|e| describe(&e))?;
    Ok(Uint8Array::new(&body).to_vec())
}

/// What a JavaScript exception says.
fn describe(error: &JsValue) -> String {
    error
        .dyn_ref::<js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}
