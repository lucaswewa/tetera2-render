//! The test scene: a clear and a triangle, drawn until the renderer follows a scene of its own.

/// A colour as the screen shows it: sRGB, eight bits a channel. A pixel read back from the screen
/// holds these values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Srgb(pub [u8; 3]);

impl Srgb {
    /// The colour in linear light, which shaders and clears are given. Drawn through an sRGB view,
    /// it's encoded back into this colour as it's written.
    pub fn linear(self) -> [f64; 3] {
        self.0.map(|channel| linear(f64::from(channel) / 255.0))
    }
}

/// An sRGB channel, from 0 to 1, in linear light.
pub(crate) fn linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The background. The page's specs check it, as `CLEAR` in `pkg/e2e/page.spec.ts`.
pub const CLEAR: Srgb = Srgb([24, 28, 36]);

/// The triangle. The page's specs check it, as `TRIANGLE` in `pkg/e2e/page.spec.ts`.
pub const TRIANGLE: Srgb = Srgb([240, 140, 40]);

const SHADER: &str = include_str!("triangle.wgsl");

/// The pipeline that draws the test triangle.
pub struct TestTriangle {
    pipeline: wgpu::RenderPipeline,
}

impl TestTriangle {
    /// A pipeline that draws on views of `format`. Give it an sRGB format, so that the colours come
    /// out as [`CLEAR`] and [`TRIANGLE`].
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> TestTriangle {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test triangle"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let [red, green, blue] = TRIANGLE.linear();
        let colour = [("red", red), ("green", green), ("blue", blue)];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("test triangle"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment_main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &colour,
                    ..Default::default()
                },
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        TestTriangle { pipeline }
    }

    /// Clears `view` and draws the triangle over it.
    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let [r, g, b] = CLEAR.linear();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("test triangle"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The browser compiles the shader only when the page starts, so check it here first, with
    /// wgpu's own WGSL front end.
    #[test]
    fn the_shader_is_valid_wgsl_with_the_entry_points_and_constants_the_pipeline_names() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("the shader parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("the shader validates");

        let entry_points: Vec<_> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(entry_points, ["vertex_main", "fragment_main"]);
        let constants: Vec<_> = module
            .overrides
            .iter()
            .filter_map(|(_, o)| o.name.as_deref())
            .collect();
        assert_eq!(constants, ["red", "green", "blue"]);
    }

    /// The GPU's sRGB encoding, as the WebGPU and Direct3D specs give it.
    fn encoded(linear: f64) -> u8 {
        let c = if linear <= 0.003_130_8 {
            linear * 12.92
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0).round() as u8
    }

    #[test]
    fn every_colour_comes_back_from_linear_light_as_it_was() {
        for channel in 0..=255 {
            let [linear, ..] = Srgb([channel, 0, 0]).linear();
            assert_eq!(encoded(linear), channel);
        }
    }
}
