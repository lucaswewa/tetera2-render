//! The worker's message loop: each message from the page decoded, given to the lifecycle, and its
//! answers posted back. The starts it asks for run as tasks of their own, since a device is
//! asynchronous to get.

use std::cell::RefCell;

use js_sys::{Object, Reflect};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{Closure, JsValue, wasm_bindgen};
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent, OffscreenCanvas};

use crate::gpu::Gpu;
use crate::lifecycle::{Attempt, Lifecycle, Start};
use crate::messages::{FromRenderer, ToRenderer, size_from_page};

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
        Ok(message) => message,
        Err(message) => return post(&FromRenderer::Error { message }),
    };
    let (start, answers) = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.message(message));
    answers.iter().for_each(post);
    if let Some(Start { attempt, canvas }) = start {
        wasm_bindgen_futures::spawn_local(async move {
            let result = Gpu::start(canvas, attempt).await;
            let answers = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.started(attempt, result));
            answers.iter().for_each(post);
        });
    }
}

/// A device's lost callback: the browser lost it, or the worker destroyed it.
pub(crate) fn lost(attempt: Attempt, message: String) {
    let answers = LIFECYCLE.with_borrow_mut(|lifecycle| lifecycle.lost(attempt, message));
    answers.iter().for_each(post);
}

/// A device's error that nothing was waiting for.
pub(crate) fn gpu_error(attempt: Attempt, message: String) {
    let answers = LIFECYCLE.with_borrow(|lifecycle| lifecycle.gpu_error(attempt, message));
    answers.iter().for_each(post);
}

fn scope() -> DedicatedWorkerGlobalScope {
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
fn post(message: &FromRenderer) {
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
    };
    set("type", JsValue::from_str(kind));
    // Only a value that can't be cloned fails to post, and these are strings and numbers. A panic
    // here would come straight back through the panic hook.
    let _ = scope().post_message(&object);
}
