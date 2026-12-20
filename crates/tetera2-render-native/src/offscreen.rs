//! Drawing offscreen on WARP, and reading the image back.

use tetera2_render::{Cache, Camera, Depth, Drawn, MeshPass, TestTriangle, World};

/// An image read back from the GPU: RGBA, eight bits a channel, in sRGB, as a screen would show
/// it. Rows run from the top, and pixels from the left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// The width, in pixels.
    pub width: u32,
    /// The height, in pixels.
    pub height: u32,
    /// The pixels, four bytes each: `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl Image {
    /// The pixel at `x` and `y`, counted from the top left.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(
            x < self.width && y < self.height,
            "({x}, {y}) is outside the image"
        );
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let mut pixel = [0; 4];
        pixel.copy_from_slice(&self.rgba[at..at + 4]);
        pixel
    }
}

/// A device on WARP, Windows' software GPU, through DX12. It draws offscreen and reads back what
/// it drew. WARP is the same rasteriser on every machine, with or without a GPU, so images drawn
/// on it can be compared with committed ones.
pub struct Offscreen {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// The format drawn in: sRGB, as the page's view of its canvas, so that the colours are the same;
/// in RGBA order, as PNG keeps them.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

impl Offscreen {
    /// Opens WARP. It fails if DX12 has no software adapter.
    pub fn warp() -> Result<Offscreen, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            // None, in every build, so that the images don't depend on the profile: wgpu's
            // default in a debug build compiles the shaders unoptimised (DEBUG), and turns on
            // D3D12's debug layer where Windows has it installed (VALIDATION). wgpu itself checks
            // every call whatever the flags.
            flags: wgpu::InstanceFlags::empty(),
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    // FXC comes with Windows. wgpu would otherwise take any DXC on the PATH,
                    // which compiles the shaders differently from one machine to another.
                    shader_compiler: wgpu::Dx12Compiler::Fxc,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .map_err(|e| format!("DX12 has no software adapter, WARP: {e}"))?;
        let info = adapter.get_info();
        if info.device_type != wgpu::DeviceType::Cpu {
            return Err(format!("DX12's fallback adapter isn't WARP: {}", info.name));
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tetera2-render-native"),
            ..Default::default()
        }))
        .map_err(|e| format!("WARP gave no device: {e}"))?;
        Ok(Offscreen { device, queue })
    }

    /// The device, for what a test makes on it, such as the GPU cache's buffers.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The device's queue, for the work a test gives it.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Draws the test scene, the clear and the triangle, at `width` by `height` pixels, and reads
    /// it back.
    pub fn draw_test_triangle(&self, width: u32, height: u32) -> Result<Image, String> {
        let texture = self.target(width, height)?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        TestTriangle::new(&self.device, FORMAT).draw(&mut encoder, &view);
        self.read_back(encoder, &texture)
    }

    /// Draws `world`, whose clusters `cache` has on this device, at `width` by `height` pixels, as
    /// the page draws a scene it follows: the mesh pass, with a camera that frames the world. Reads
    /// it back, with what it drew.
    pub fn draw(
        &self,
        world: &World,
        cache: &Cache,
        width: u32,
        height: u32,
    ) -> Result<(Image, Drawn), String> {
        let texture = self.target(width, height)?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = Depth::new(&self.device, width, height);
        let aspect = f64::from(width) / f64::from(height);
        let camera = Camera::framing(world.bounds().as_ref(), aspect);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut pass = MeshPass::new(&self.device, FORMAT);
        let drawn = pass.draw(
            &self.device,
            &self.queue,
            &mut encoder,
            &view,
            &depth,
            world,
            cache,
            &camera,
        );
        Ok((self.read_back(encoder, &texture)?, drawn))
    }

    /// A texture to draw on and read back, of `width` by `height` pixels.
    fn target(&self, width: u32, height: u32) -> Result<wgpu::Texture, String> {
        let largest = self.device.limits().max_texture_dimension_2d;
        if !(1..=largest).contains(&width) || !(1..=largest).contains(&height) {
            return Err(format!(
                "WARP can't draw {width} × {height} pixels: each side is from 1 to {largest}"
            ));
        }
        Ok(self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }))
    }

    /// Copies `texture` into a buffer after the work in `encoder`, and waits for it.
    fn read_back(
        &self,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Result<Image, String> {
        let wgpu::Extent3d { width, height, .. } = texture.size();
        let row = width * 4;
        // A copy's rows start 256 bytes apart, at least.
        let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);

        let slice = buffer.slice(..);
        let (mapped, is_mapped) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            // The receiver waits below, so it's still there.
            let _ = mapped.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("WARP didn't finish drawing: {e}"))?;
        is_mapped
            .recv()
            .map_err(|_| "The read-back buffer was never mapped".to_owned())?
            .map_err(|e| format!("The read-back buffer couldn't be mapped: {e}"))?;
        let rows = slice
            .get_mapped_range()
            .map_err(|e| format!("The read-back buffer couldn't be read: {e}"))?;
        let rgba = rows
            .chunks(stride as usize)
            .flat_map(|padded| &padded[..row as usize])
            .copied()
            .collect();
        Ok(Image {
            width,
            height,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// wgpu would panic on a texture with no pixels, or too many.
    #[test]
    fn a_size_warp_cant_draw_is_refused() {
        let offscreen = Offscreen::warp().expect("WARP opens");
        let largest = offscreen.device.limits().max_texture_dimension_2d;
        for (width, height) in [(0, 10), (10, 0), (largest + 1, 10)] {
            assert!(offscreen.draw_test_triangle(width, height).is_err());
        }
    }

    #[test]
    fn a_pixel_is_found_by_its_column_and_row() {
        let image = Image {
            width: 2,
            height: 2,
            rgba: (0..16).collect(),
        };
        assert_eq!(image.pixel(1, 0), [4, 5, 6, 7]);
        assert_eq!(image.pixel(0, 1), [8, 9, 10, 11]);
    }
}
