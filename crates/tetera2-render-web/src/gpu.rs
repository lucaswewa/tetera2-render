//! The GPU on the worker's canvas: WebGPU, through wgpu.

use std::sync::Arc;

use tetera2_protocol::Handle;
use tetera2_protocol::mesh::Contents;
use tetera2_render::{Cache, Size, TestTriangle};
use web_sys::OffscreenCanvas;

use crate::lifecycle::{Attempt, Surface};
use crate::worker;

/// A device of its own, drawing on one canvas.
pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// The canvas's configuration: its format, and its size once it has drawn.
    config: wgpu::SurfaceConfiguration,
    triangle: TestTriangle,
    /// The clusters the chunk fetcher uploaded, on this device.
    cache: Cache,
}

impl Gpu {
    /// Opens the GPU on `canvas`: an adapter that can draw on it, and a device. The device reports
    /// its loss and its errors to the worker, as `attempt`'s.
    pub async fn start(canvas: OffscreenCanvas, attempt: Attempt) -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas))
            .map_err(|e| format!("The canvas can't draw with WebGPU: {e}"))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                // No power preference: on Windows, the browser ignores it, and warns.
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("The browser has no GPU adapter for WebGPU: {e}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("tetera2-render"),
                // All the adapter has: the largest canvas it can draw, and later the largest
                // buffers.
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("The GPU adapter gave no device: {e}"))?;
        device.set_device_lost_callback(move |_reason, message| worker::lost(attempt, message));
        device.on_uncaptured_error(Arc::new(move |error| {
            worker::gpu_error(attempt, error.to_string());
        }));

        // The browser's preferred format comes first. The canvas has no sRGB format, but views of
        // it can be sRGB, so that shaders work in linear light.
        let format = *surface
            .get_capabilities(&adapter)
            .formats
            .first()
            .ok_or("The canvas has no format to draw in")?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            // Configured on the first draw, at the canvas's size.
            width: 0,
            height: 0,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![format.add_srgb_suffix()],
        };
        let triangle = TestTriangle::new(&device, format.add_srgb_suffix());
        Ok(Gpu {
            surface,
            device,
            queue,
            config,
            triangle,
            cache: Cache::default(),
        })
    }

    /// Uploads the cluster `handle` to this device, unless it's there already.
    pub fn upload(&mut self, handle: Handle, contents: &Contents) {
        self.cache.upload(&self.device, handle, contents);
    }

    /// Destroys the cluster `handle`'s buffers.
    pub fn release(&mut self, handle: &Handle) {
        self.cache.release(handle);
    }
}

impl Surface for Gpu {
    fn draw(&mut self, size: Size) -> Result<Size, String> {
        let size = size.clamped(self.device.limits().max_texture_dimension_2d);
        if (size.width, size.height) != (self.config.width, self.config.height) {
            // This sets the canvas's width and height too.
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
        }
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            other => return Err(format!("The canvas had no texture to draw on: {other:?}")),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.config.format.add_srgb_suffix()),
            ..Default::default()
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.triangle.draw(&mut encoder, &view);
        self.queue.submit([encoder.finish()]);
        self.queue.present(texture);
        Ok(size)
    }

    fn destroy(self) {
        // Dropping a device on the web leaves it to the garbage collector, with its memory.
        self.device.destroy();
    }
}
