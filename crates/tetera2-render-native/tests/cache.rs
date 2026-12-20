//! The GPU cache on a real device, WARP's: each cluster uploaded once, however often it comes, and
//! its buffers gone once it's released.

use tetera2_protocol::Handle;
use tetera2_protocol::mesh::{Contents, Vertex};
use tetera2_render::Cache;
use tetera2_render_native::Offscreen;

/// A cluster of one triangle, whose first corner is at `x`.
fn triangle(x: f32) -> Contents {
    let vertices = [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]
        .into_iter()
        .flat_map(|position| Vertex::new(position, [0.0, 0.0, 1.0]).to_bytes())
        .collect();
    Contents {
        vertices,
        indices: vec![0, 1, 2],
    }
}

fn handle(n: u8) -> Handle {
    Handle::from_bytes([n; Handle::LENGTH])
}

/// A triangle's buffers: 3 vertices of 16 bytes, and 3 `u16` indices padded to 4 bytes.
const TRIANGLE_BYTES: u64 = 3 * 16 + 8;

#[test]
fn a_cluster_is_uploaded_once_however_often_it_comes() {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let device = offscreen.device();
    let mut cache = Cache::default();

    assert!(cache.upload(device, handle(1), &triangle(0.0)));
    // A handle names one content for ever, so whatever comes with it again is the same.
    assert!(!cache.upload(device, handle(1), &triangle(5.0)));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.bytes(), TRIANGLE_BYTES);

    let buffers = cache.get(&handle(1)).expect("the cluster is cached");
    assert_eq!(buffers.vertices.size(), 3 * 16);
    assert!(
        buffers
            .vertices
            .usage()
            .contains(wgpu::BufferUsages::VERTEX)
    );
    assert_eq!(buffers.indices.size(), 8);
    assert!(buffers.indices.usage().contains(wgpu::BufferUsages::INDEX));
    assert_eq!(buffers.format, wgpu::IndexFormat::Uint16);
    assert_eq!(buffers.count, 3);
}

#[test]
fn a_released_cluster_is_gone_and_the_others_stay() {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let device = offscreen.device();
    let mut cache = Cache::default();
    cache.upload(device, handle(1), &triangle(0.0));
    cache.upload(device, handle(2), &triangle(1.0));
    assert_eq!((cache.len(), cache.bytes()), (2, 2 * TRIANGLE_BYTES));

    assert!(cache.release(&handle(1)));
    assert!(!cache.release(&handle(1)), "a cluster is released once");
    assert!(cache.get(&handle(1)).is_none());
    assert!(cache.get(&handle(2)).is_some());
    assert_eq!((cache.len(), cache.bytes()), (1, TRIANGLE_BYTES));

    // Once released, it's uploaded again when it comes again.
    assert!(cache.upload(device, handle(1), &triangle(0.0)));
    assert_eq!(cache.len(), 2);
}
