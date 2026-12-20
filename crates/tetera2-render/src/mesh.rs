//! The lit mesh pass: the world's meshes, placed relative to the camera, lit by a headlight, with
//! depth in reversed Z (`mesh.wgsl`, and `camera.rs` for the transforms).
//!
//! - **Each entity drawn** has its model-view matrix, its normals' and its colour in a storage
//!   buffer, written each frame, and its draws find them by their instance index: a draw for each
//!   of its clusters on the GPU.
//! - **Both sides of a triangle are drawn,** and the side seen is lit: a mesh needn't be closed,
//!   and through a hole its inside shows.
//! - **The clear colour** is the test scene's, [`CLEAR`].

use std::num::NonZeroU64;

use crate::cache::{Cache, ClusterBuffers};
use crate::camera::{Camera, Relative};
use crate::triangle::CLEAR;
use crate::world::{World, level};

const SHADER: &str = include_str!("mesh.wgsl");

/// The depth buffer's format.
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The frame's bytes in the uniform buffer: the projection.
const FRAME: u64 = 64;

/// An entity's bytes in the storage buffer: its model-view matrix, its normals' 3 × 3 as three
/// columns of four, and its colour, in four.
const ENTITY: u64 = 64 + 48 + 16;

/// The entities the storage buffer holds at first. It grows to the next power of two.
const ENTITIES: u64 = 64;

/// A depth buffer, at the size of the view drawn with it.
#[derive(Debug)]
pub struct Depth {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Depth {
    /// A depth buffer of `width` by `height` pixels on `device`.
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Depth {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Depth { texture, view }
    }

    /// Its width and height, in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    /// Its bytes on the GPU: four a pixel.
    pub fn bytes(&self) -> u64 {
        let (width, height) = self.size();
        u64::from(width) * u64::from(height) * 4
    }

    /// Frees its memory now: on the web, a dropped texture's waits for the garbage collector.
    pub fn destroy(&self) {
        self.texture.destroy();
    }
}

/// What a frame drew.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    /// The triangles.
    pub triangles: u64,
}

/// The pipeline that draws meshes, and its buffers.
#[derive(Debug)]
pub struct MeshPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// The frame's uniforms: the projection.
    frame: wgpu::Buffer,
    /// The entities drawn: their matrices and colours.
    entities: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl MeshPass {
    /// A pipeline that draws on views of `format`, with a [`Depth`] buffer. Give it an sRGB format,
    /// as the test scene's, so that it works in linear light.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> MeshPass {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meshes"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let buffer = |binding, ty, size| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size),
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meshes"),
            entries: &[
                buffer(0, wgpu::BufferBindingType::Uniform, FRAME),
                buffer(
                    1,
                    wgpu::BufferBindingType::Storage { read_only: true },
                    ENTITY,
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meshes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meshes"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                // A vertex as the protocol has it: a position, then its normal's encoding.
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x2],
                })],
            },
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                // Reversed Z: nearer is greater.
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("the frame"),
            size: FRAME,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entities = entities(device, ENTITIES);
        let group = group(device, &layout, &frame, &entities);
        MeshPass {
            pipeline,
            layout,
            frame,
            entities,
            group,
        }
    }

    /// Clears `view` and `depth`, then draws the meshes of `world` whose clusters `cache` has, as
    /// `camera` sees them.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth: &Depth,
        world: &World,
        cache: &Cache,
        camera: &Camera,
    ) -> Drawn {
        // Each entity with clusters on the GPU, and its draws: one a cluster.
        let mut entities = Vec::new();
        let mut draws: Vec<(&ClusterBuffers, u32)> = Vec::new();
        for placed in world.placed() {
            let here = |handle: &_| cache.get(handle).is_some();
            let Some(level) = level(placed.mesh, here) else {
                continue;
            };
            let clusters: Vec<_> = level
                .clusters
                .iter()
                .filter_map(|cluster| cache.get(&cluster.handle))
                .collect();
            if clusters.is_empty() {
                continue;
            }
            // Fewer entities than a u32 holds: each has a mesh frame here.
            let index = u32::try_from(entities.len() as u64 / ENTITY).unwrap_or(u32::MAX);
            entities.extend(entity(&camera.relative(placed.transform), placed.colour));
            draws.extend(clusters.into_iter().map(|cluster| (cluster, index)));
        }

        let (width, height) = depth.size();
        let aspect = f64::from(width) / f64::from(height);
        let projection = camera.projection(aspect);
        queue.write_buffer(&self.frame, 0, &projection.map(f32::to_le_bytes).concat());
        self.reserve(device, entities.len() as u64 / ENTITY);
        if !entities.is_empty() {
            queue.write_buffer(&self.entities, 0, &entities);
        }

        let [r, g, b] = CLEAR.linear();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("meshes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth.view,
                depth_ops: Some(wgpu::Operations {
                    // Reversed Z: 0 is infinitely far.
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        let mut drawn = Drawn::default();
        for (cluster, index) in draws {
            pass.set_vertex_buffer(0, cluster.vertices.slice(..));
            pass.set_index_buffer(cluster.indices.slice(..), cluster.format);
            pass.draw_indexed(0..cluster.count, 0, index..index + 1);
            drawn.triangles += u64::from(cluster.count / 3);
        }
        drawn
    }

    /// The bytes of its buffers on the GPU.
    pub fn bytes(&self) -> u64 {
        self.frame.size() + self.entities.size()
    }

    /// Makes room for `count` entities, in a larger buffer if they don't fit: the next power of
    /// two. The old one is destroyed, as on the web its memory would wait for the garbage
    /// collector; the frames already submitted keep it until they're done.
    fn reserve(&mut self, device: &wgpu::Device, count: u64) {
        if count * ENTITY <= self.entities.size() {
            return;
        }
        self.entities.destroy();
        self.entities = entities(device, count.next_power_of_two());
        self.group = group(device, &self.layout, &self.frame, &self.entities);
    }
}

/// A storage buffer for `count` entities.
fn entities(device: &wgpu::Device, count: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("the entities"),
        size: count * ENTITY,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    entities: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("meshes"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: entities.as_entire_binding(),
            },
        ],
    })
}

/// An entity's bytes in the storage buffer, as `mesh.wgsl`'s `Entity` lays them out.
fn entity(relative: &Relative, colour: [f32; 3]) -> Vec<u8> {
    let normals = relative
        .normals
        .iter()
        .flat_map(|&[x, y, z]| [x, y, z, 0.0]);
    let floats = relative.model_view.into_iter().chain(normals);
    let floats = floats.chain(colour).chain([1.0]);
    floats.flat_map(f32::to_le_bytes).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid_wgsl_with_the_entry_points_the_pipeline_names() {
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
    }

    /// The storage buffer's layout is the shader's: each entity's fields at their offsets, and
    /// the entities `ENTITY` bytes apart.
    #[test]
    fn an_entity_is_laid_out_as_the_shader_reads_it() {
        let module = naga::front::wgsl::parse_str(SHADER).unwrap();
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let (handle, shaders) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Entity"))
            .expect("the shader has an Entity");
        let naga::TypeInner::Struct { members, .. } = &shaders.inner else {
            panic!("an Entity is a struct");
        };
        let offsets: Vec<_> = members
            .iter()
            .map(|m| (m.name.as_deref(), m.offset))
            .collect();
        assert_eq!(
            offsets,
            [
                (Some("model_view"), 0),
                (Some("normals"), 64),
                (Some("colour"), 112)
            ]
        );
        assert_eq!(u64::from(layouter[handle].size), ENTITY);

        let relative = Relative {
            model_view: std::array::from_fn(|n| n as f32),
            normals: [[16.0, 17.0, 18.0], [19.0, 20.0, 21.0], [22.0, 23.0, 24.0]],
        };
        let bytes = entity(&relative, [25.0, 26.0, 27.0]);
        assert_eq!(bytes.len() as u64, ENTITY);
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        assert_eq!(floats[16..20], [16.0, 17.0, 18.0, 0.0]);
        assert_eq!(floats[28..], [25.0, 26.0, 27.0, 1.0]);
    }
}
