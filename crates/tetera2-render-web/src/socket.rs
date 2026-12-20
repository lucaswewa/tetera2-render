//! The subscription's platform, in the worker: its WebSocket, the snapshots' fetches and the
//! pauses. Each event goes to the subscription's logic (`subscription.rs`), and what it asks for is
//! done here.
//!
//! - **One handler of each kind serves every socket,** and finds the socket's number by the
//!   event's target, so that nothing is made, or leaked, a socket. A socket given up loses its
//!   handlers, so that its events never come back.
//! - **A fetch carries the token as a bearer token,** as a page's `fetch` can.
//! - **A pause is a timeout** whose callback frees itself once it's called.

use std::cell::RefCell;

use js_sys::Uint8Array;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{Closure, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    CloseEvent, Event, Headers, MessageEvent, Request, RequestInit, Response, WebSocket,
};

use crate::subscription::{Core, Effect, Subscription};
use crate::worker::{post, scope};

/// The code of a connection lost without a close, which a browser gives such a socket.
const ABNORMAL: u16 = 1006;

thread_local! {
    /// The subscription, and the sockets open for it. A worker has one thread, so its events
    /// reach them here.
    static FOLLOWING: RefCell<Following> = RefCell::new(Following::default());
    /// The handlers every socket shares.
    static HANDLERS: Handlers = Handlers::new();
}

#[derive(Default)]
struct Following {
    subscription: Subscription,
    /// The sockets open, by their numbers.
    sockets: Vec<(u64, WebSocket)>,
}

/// Follows `core`'s scene, in place of the core it followed.
pub fn connect(core: Core) {
    run(|subscription| subscription.connect(core));
}

/// Stops following the core.
pub fn stop() {
    run(Subscription::stop);
}

/// Gives the subscription an event, then does what it asks.
fn run(event: impl FnOnce(&mut Subscription) -> Vec<Effect>) {
    let effects = FOLLOWING.with_borrow_mut(|following| event(&mut following.subscription));
    effects.into_iter().for_each(perform);
}

fn perform(effect: Effect) {
    match effect {
        Effect::Open { socket, url } => open(socket, &url),
        Effect::Send { socket, text } => {
            // A send fails only on a socket that's closing: its close comes next.
            if let Some(open) = find(socket) {
                let _ = open.send_with_str(&text);
            }
        }
        Effect::Close { socket } => {
            let removed = FOLLOWING.with_borrow_mut(|following| remove(following, socket));
            if let Some(closed) = removed {
                detach(&closed);
                let _ = closed.close();
            }
        }
        Effect::Fetch { fetch, url, token } => wasm_bindgen_futures::spawn_local(async move {
            let fetched = get(&url, token.as_deref()).await;
            run(|subscription| subscription.fetched(fetch, fetched));
        }),
        Effect::Wait { pause, after } => {
            let due = Closure::once_into_js(move || run(|subscription| subscription.due(pause)));
            let millis = i32::try_from(after.as_millis()).unwrap_or(i32::MAX);
            let _ = scope()
                .set_timeout_with_callback_and_timeout_and_arguments_0(due.unchecked_ref(), millis);
        }
        Effect::Post(message) => post(&message),
    }
}

fn open(socket: u64, url: &str) {
    match WebSocket::new(url) {
        Ok(opened) => {
            HANDLERS.with(|handlers| handlers.attach(&opened));
            FOLLOWING.with_borrow_mut(|following| following.sockets.push((socket, opened)));
        }
        // An address the browser won't open a socket to: as a socket lost at once.
        Err(e) => {
            let reason = describe(&e);
            run(|subscription| subscription.closed(socket, ABNORMAL, &reason));
        }
    }
}

/// The socket numbered `socket`, if it's open.
fn find(socket: u64) -> Option<WebSocket> {
    FOLLOWING.with_borrow(|following| {
        following
            .sockets
            .iter()
            .find(|(number, _)| *number == socket)
            .map(|(_, open)| open.clone())
    })
}

fn remove(following: &mut Following, socket: u64) -> Option<WebSocket> {
    let at = following
        .sockets
        .iter()
        .position(|(number, _)| *number == socket)?;
    Some(following.sockets.swap_remove(at).1)
}

/// The number of the socket that `event` is for, if it's open: removed from those open if the
/// event is its close.
fn number(event: &Event, closes: bool) -> Option<u64> {
    let target: WebSocket = event.target()?.dyn_into().ok()?;
    FOLLOWING.with_borrow_mut(|following| {
        let &(socket, _) = following.sockets.iter().find(|(_, open)| *open == target)?;
        if closes {
            remove(following, socket);
        }
        Some(socket)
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
                if let Some(socket) = number(&event, false) {
                    run(|subscription| subscription.opened(socket));
                }
            }),
            message: Closure::new(|event: MessageEvent| {
                // A binary message isn't the subscription's, and is read as nothing.
                let text = event.data().as_string().unwrap_or_default();
                if let Some(socket) = number(&event, false) {
                    run(|subscription| subscription.received(socket, &text));
                }
            }),
            close: Closure::new(|event: CloseEvent| {
                if let Some(socket) = number(&event, true) {
                    let reason = event.reason();
                    run(|subscription| subscription.closed(socket, event.code(), &reason));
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
