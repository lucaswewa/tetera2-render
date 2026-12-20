//! The mesh pass's decoding of a normal, run on WARP, against the protocol's, `Vertex::normal`. The
//! golden images show it only as shading, which would hide a small error.

use std::sync::mpsc;

use tetera2_protocol::mesh::Vertex;
use tetera2_render_native::Offscreen;
use wgpu::util::DeviceExt;

/// The mesh pass's shader, whose `decoded` this runs.
const SHADER: &str = include_str!("../../tetera2-render/src/mesh.wgsl");

/// Each encoding decoded by the shader's `decoded`, then normalized, as the vertex stage does.
const KERNEL: &str = "
@group(0) @binding(0) var<storage, read> encodings: array<vec2f>;
@group(0) @binding(1) var<storage, read_write> normals: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&encodings) {
        normals[id.x] = vec4f(normalize(decoded(encodings[id.x])), 0.0);
    }
}
";

/// The shader's `decoded`, from its `fn` to its closing brace.
fn decoded() -> &'static str {
    let start = SHADER
        .find("fn decoded(")
        .expect("the mesh shader decodes normals");
    let length = SHADER[start..].find("\n}\n").expect("`decoded` ends") + 2;
    &SHADER[start..start + length]
}

/// Normals all around: the axes, and the octants' edges, where the encoding folds; then 2,000
/// along a spiral over the sphere, evenly apart.
fn normals() -> Vec<[f32; 3]> {
    let edges = [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
        [1, 1, 0],
        [1, -1, 0],
        [-1, -1, 0],
        [1, 0, -1],
        [0, 1, -1],
        [-1, 0, -1],
        [0, -1, -1],
        [1, 1, -1],
        [-1, -1, -1],
    ];
    let mut normals: Vec<[f32; 3]> = edges.iter().map(|n| n.map(|x| x as f32)).collect();
    let count = 2_000;
    for n in 0..count {
        let z = 1.0 - 2.0 * (n as f32 + 0.5) / count as f32;
        let out = (1.0 - z * z).sqrt();
        // The golden angle, in radians.
        let around = n as f32 * 2.399_963;
        normals.push([out * around.cos(), out * around.sin(), z]);
    }
    normals
}

#[test]
fn the_shader_decodes_a_normal_as_the_protocol_does() {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let (device, queue) = (offscreen.device(), offscreen.queue());
    let vertices: Vec<Vertex> = normals()
        .into_iter()
        .map(|normal| Vertex::new([0.0; 3], normal))
        .collect();
    // As the vertex stage reads snorm16x2.
    let snorm = |value: i16| (f32::from(value) / 32767.0).max(-1.0);
    let encodings = vertices.iter().flat_map(|v| v.octahedral.map(snorm));
    let encodings: Vec<u8> = encodings.flat_map(f32::to_le_bytes).collect();
    let size = vertices.len() as u64 * 16;
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("encodings"),
        contents: &encodings,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let buffer = |label, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(
        "normals",
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let read = buffer(
        "read back",
        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("decoding"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{KERNEL}", decoded()).into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("decoding"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("decoding"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        let count = u32::try_from(vertices.len()).unwrap();
        pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    queue.submit([encoder.finish()]);

    let slice = read.slice(..);
    let (mapped, is_mapped) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = mapped.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("WARP finishes");
    is_mapped.recv().unwrap().expect("the normals can be read");
    let bytes = slice.get_mapped_range().expect("the normals are mapped");
    let decoded = bytes.as_chunks::<16>().0.iter().map(|normal| {
        let (floats, _) = normal.as_chunks::<4>();
        [0, 1, 2].map(|axis| f32::from_le_bytes(floats[axis]))
    });

    for (vertex, decoded) in vertices.iter().zip(decoded) {
        let expected = vertex.normal();
        let off = (0..3).map(|axis| (decoded[axis] - expected[axis]).abs());
        assert!(
            off.fold(0.0, f32::max) < 1e-5,
            "{:?} decodes to {decoded:?}, not {expected:?}",
            vertex.octahedral
        );
    }
}
