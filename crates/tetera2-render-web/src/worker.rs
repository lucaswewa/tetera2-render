//! The worker's message loop: each message from the page decoded, given to the lifecycle, or for a
//! connect to the subscription and the fetcher (`socket.rs`), and their answers posted back. The
//! starts it asks for run as tasks of their own, since a device is asynchronous to get.
//!
//! The fetcher's clusters go to the GPU's cache on the device drawing, so the fetcher is told
//! each time a device starts drawing, or the one drawing goes.

use std::cell::RefCell;

use js_sys::{Array, Object, Reflect};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{Closure, JsValue, wasm_bindgen};
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent, OffscreenCanvas};

use tetera2_protocol::Handle;
use tetera2_protocol::mesh::Contents;

use crate::gpu::Gpu;
use crate::lifecycle::{Attempt, Lifecycle, Start};
use crate::messages::{FromRenderer, ToRenderer, size_from_page};
use crate::socket;
use crate::subscription::Core;

thread_local! {
    /// The worker's lifecycle. A worker has one thread, and wgpu's callbacks must be `Send`, so
    /// they reach it here, with only their start's number, rather than through a reference.
    static LIFECYCLE: RefCell<Lifecycle<Gpu>> = RefCell::new(Lifecycle::default());
}

/// Starts the message loop, then tells the page that the renderer is ready. The worker's script
/// calls it once the wasm is loaded.
#[wasm_bindgen]
pub fn run() {
    std::panic::set_hook(Box::new(|info| {
        let message = format!("The renderer panicked: {info}");
        post(&FromRenderer::Error { message });
    }));
    let receive = Closure::<dyn Fn(MessageEvent)>::new(|event: MessageEvent| {
        receive(&event.data());
    });
    scope().set_onmessage(Some(receive.as_ref().unchecked_ref()));
    // The loop lasts as long as the worker does.
    receive.forget();
    let version = crate::version();
    post(&FromRenderer::Ready { version });
}

fn receive(data: &JsValue) {
    let message = match decode(data) {
        Ok(ToRenderer::Connect(core)) => return socket::connect(core),
        Ok(message) => message,
        Err(message) => return post(&FromRenderer::Error { message }),
    };
    if matches!(message, ToRenderer::Stop) {
        socket::stop();
    }
    let (start, answers) = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.message(message));
    // The fetcher hears of the device first, so that its statistics reach the page before the
    // answers do: after `stopped`, the page terminates the worker.
    device();
    answers.iter().for_each(post);
    if let Some(Start { attempt, canvas }) = start {
        wasm_bindgen_futures::spawn_local(async move {
            let result = Gpu::start(canvas, attempt).await;
            let answers = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.started(attempt, result));
            answers.iter().for_each(post);
            device();
        });
    }
}

/// A device's lost callback: the browser lost it, or the worker destroyed it.
pub(crate) fn lost(attempt: Attempt, message: String) {
    let answers = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.lost(attempt, message));
    answers.iter().for_each(post);
    device();
}

/// Tells the fetcher whether a device draws, which its clusters go to.
fn device() {
    let drawing = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.drawing().is_some());
    socket::device(drawing);
}

/// Uploads a cluster the fetcher decoded to the device drawing.
pub(crate) fn upload(handle: Handle, contents: &Contents) {
    LIFECYCLE.with_borrow_mut(|lifecycle| {
        if let Some(gpu) = lifecycle.drawing() {
            gpu.upload(handle, contents);
        }
    });
}

/// Destroys a cluster's buffers on the device drawing.
pub(crate) fn release(handle: &Handle) {
    LIFECYCLE.with_borrow_mut(|lifecycle| {
        if let Some(gpu) = lifecycle.drawing() {
            gpu.release(handle);
        }
    });
}

/// A device's error that nothing was waiting for.
pub(crate) fn gpu_error(attempt: Attempt, message: String) {
    let answers = LIFECYCLE.with_borrow(|lifecycle| lifecycle.gpu_error(attempt, message));
    answers.iter().for_each(post);
}

/// The worker's global scope.
pub(crate) fn scope() -> DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// A message from the page, as `messages.ts` gives it.
fn decode(data: &JsValue) -> Result<ToRenderer<OffscreenCanvas>, String> {
    let kind = field(data, "type")?
        .as_string()
        .ok_or("A message's type isn't a string")?;
    match kind.as_str() {
        "start" => {
            let canvas = field(data, "canvas")?
                .dyn_into()
                .map_err(|_| "A start's canvas isn't an OffscreenCanvas")?;
            let size = size(&field(data, "size")?)?;
            Ok(ToRenderer::Start { canvas, size })
        }
        "resize" => Ok(ToRenderer::Resize(size(&field(data, "size")?)?)),
        "connect" => {
            let endpoint = field(data, "endpoint")?
                .as_string()
                .ok_or("A connect's endpoint isn't a string")?;
            let token = field(data, "token")?;
            let token = if token.is_undefined() || token.is_null() {
                None
            } else {
                let token = token.as_string();
                Some(token.ok_or("A connect's token isn't a string")?)
            };
            Ok(ToRenderer::Connect(Core::new(&endpoint, token.as_deref())?))
        }
        "stop" => Ok(ToRenderer::Stop),
        other => Err(format!("The renderer has no message {other:?}")),
    }
}

fn field(object: &JsValue, name: &str) -> Result<JsValue, String> {
    if !object.is_object() {
        return Err(format!("A message isn't an object, so it has no {name:?}"));
    }
    Reflect::get(object, &JsValue::from_str(name)).map_err(|_| format!("{name:?} can't be read"))
}

fn size(value: &JsValue) -> Result<tetera2_render::Size, String> {
    let number = |name: &str| {
        field(value, name)?
            .as_f64()
            .ok_or_else(|| format!("The canvas's {name:?} isn't a number"))
    };
    size_from_page(
        number("width")?,
        number("height")?,
        number("devicePixelRatio")?,
    )
}

/// Posts a message to the page, as `messages.ts` has it.
pub(crate) fn post(message: &FromRenderer) {
    let object = Object::new();
    let set = |name: &str, value: JsValue| {
        // Setting a property of a plain object can't fail.
        let _ = Reflect::set(&object, &JsValue::from_str(name), &value);
    };
    let kind = match message {
        FromRenderer::Ready { version } => {
            set("version", JsValue::from_str(version));
            "ready"
        }
        FromRenderer::Started => "started",
        FromRenderer::Frame { width, height } => {
            set("width", JsValue::from(*width));
            set("height", JsValue::from(*height));
            "frame"
        }
        FromRenderer::DeviceLost { message } => {
            set("message", JsValue::from_str(message));
            "device-lost"
        }
        FromRenderer::Error { message } => {
            set("message", JsValue::from_str(message));
            "error"
        }
        FromRenderer::Stopped => "stopped",
        FromRenderer::Connecting { since } => {
            let since = since.map_or(JsValue::NULL, |since| number(since.get()));
            set("since", since);
            "connecting"
        }
        FromRenderer::Following { version, snapshot } => {
            set("version", number(version.get()));
            set("snapshot", JsValue::from_bool(*snapshot));
            "following"
        }
        FromRenderer::Scene {
            version,
            entities,
            applied,
        } => {
            set("version", number(version.get()));
            set("entities", JsValue::from_f64(*entities as f64));
            let added = applied.added.iter().map(|(id, kind)| {
                let entity = Object::new();
                let _ = Reflect::set(&entity, &"id".into(), &number(id.get()));
                let _ = Reflect::set(&entity, &"kind".into(), &JsValue::from_str(kind));
                JsValue::from(entity)
            });
            set("added", added.collect::<Array>().into());
            let ids = |ids: &[tetera2_protocol::EntityId]| {
                ids.iter().map(|id| number(id.get())).collect::<Array>()
            };
            set("removed", ids(&applied.removed).into());
            set("changed", ids(&applied.changed).into());
            "scene"
        }
        FromRenderer::ConnectionLost { message } => {
            set("message", JsValue::from_str(message));
            "connection-lost"
        }
        FromRenderer::Chunks(statistics) => {
            let fields = Object::new();
            let field = |name: &str, value: JsValue| {
                let _ = Reflect::set(&fields, &JsValue::from_str(name), &value);
            };
            field("requested", number(statistics.requested));
            field("received", number(statistics.received));
            field("cancelled", number(statistics.cancelled));
            field("cached", number(statistics.cached));
            field("inFlight", JsValue::from_f64(statistics.in_flight as f64));
            field("onGpu", JsValue::from_f64(statistics.on_gpu as f64));
            field("connected", JsValue::from_bool(statistics.connected));
            set("statistics", fields.into());
            "chunks"
        }
    };
    set("type", JsValue::from_str(kind));
    // Only a value that can't be cloned fails to post, and these are strings and numbers. A panic
    // here would come straight back through the panic hook.
    let _ = scope().post_message(&object);
}

/// An id, a version or a count as a JavaScript number, which holds it exactly: the protocol keeps
/// them below 2^53, and no count gets there.
fn number(value: u64) -> JsValue {
    JsValue::from_f64(value as f64)
}
