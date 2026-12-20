//! The GPU's copies of the clusters the scene draws, by their content hashes (tetera2's ADR-0002,
//! decision 3: data is addressed immutably). A handle names one content for ever, so a cluster's
//! buffers are made once, however many entities draw it.
//!
//! - **The key is the cluster frame's handle,** as its mesh frame lists it.
//! - **A cluster is uploaded once:** an upload of a handle the cache has does nothing.
//! - **It stays until it's released,** which the worker's chunk fetcher does once no mesh it keeps
//!   lists it, or until its device goes: a new device starts with a cache of its own, empty.
//! - **Releasing destroys its buffers** rather than dropping them: on the web, a dropped buffer's
//!   memory waits for the garbage collector.
//! - **Indices are kept as `u16`,** in half the memory: a cluster has at most 65,536 vertices, so
//!   each of its indices fits. Indices that don't, which no cluster's decoder gives, are kept as
//!   `u32`.

use std::collections::HashMap;

use tetera2_protocol::Handle;
use tetera2_protocol::mesh::Contents;
use wgpu::util::DeviceExt;

/// A cluster's buffers on the GPU.
#[derive(Debug)]
pub struct ClusterBuffers {
    /// Its vertices, as the protocol lays them out: a position in three `f32`, then a normal in
    /// two `snorm16`.
    pub vertices: wgpu::Buffer,
    /// Its triangles' indices, three a triangle.
    pub indices: wgpu::Buffer,
    /// The indices' format.
    pub format: wgpu::IndexFormat,
    /// How many indices there are.
    pub count: u32,
}

/// The clusters on one device, by their handles.
#[derive(Debug, Default)]
pub struct Cache {
    clusters: HashMap<Handle, ClusterBuffers>,
    /// The bytes of their buffers.
    bytes: u64,
}

impl Cache {
    /// Uploads the cluster `handle`, whose contents are `contents`, to `device`, unless the cache
    /// has it already: whether it was uploaded.
    pub fn upload(&mut self, device: &wgpu::Device, handle: Handle, contents: &Contents) -> bool {
        if self.clusters.contains_key(&handle) {
            return false;
        }
        let (format, indices) = index_bytes(&contents.indices);
        let buffer = |contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("a cluster"),
                contents,
                usage,
            })
        };
        let buffers = ClusterBuffers {
            vertices: buffer(&contents.vertices, wgpu::BufferUsages::VERTEX),
            indices: buffer(&indices, wgpu::BufferUsages::INDEX),
            format,
            // A cluster's decoder gives at most 3 × 65,536 indices.
            count: u32::try_from(contents.indices.len()).unwrap_or(u32::MAX),
        };
        self.bytes += buffers.vertices.size() + buffers.indices.size();
        self.clusters.insert(handle, buffers);
        true
    }

    /// Destroys the cluster `handle`'s buffers: whether the cache had them.
    pub fn release(&mut self, handle: &Handle) -> bool {
        let Some(buffers) = self.clusters.remove(handle) else {
            return false;
        };
        self.bytes -= buffers.vertices.size() + buffers.indices.size();
        buffers.vertices.destroy();
        buffers.indices.destroy();
        true
    }

    /// The cluster `handle`'s buffers, if the cache has them.
    pub fn get(&self, handle: &Handle) -> Option<&ClusterBuffers> {
        self.clusters.get(handle)
    }

    /// How many clusters the cache has.
    pub fn len(&self) -> usize {
        self.clusters.len()
    }

    /// Whether the cache has no clusters.
    pub fn is_empty(&self) -> bool {
        self.clusters.is_empty()
    }

    /// The bytes of the clusters' buffers, as the device made them: each padded to 4 bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// The indices' bytes, little-endian, in the narrowest format that holds them all.
fn index_bytes(indices: &[u32]) -> (wgpu::IndexFormat, Vec<u8>) {
    let narrow: Option<Vec<u16>> = indices.iter().map(|&i| u16::try_from(i).ok()).collect();
    match narrow {
        Some(narrow) => (
            wgpu::IndexFormat::Uint16,
            narrow.iter().flat_map(|i| i.to_le_bytes()).collect(),
        ),
        None => (
            wgpu::IndexFormat::Uint32,
            indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_that_fit_are_kept_as_u16() {
        let (format, bytes) = index_bytes(&[0, 1, 65_535]);
        assert_eq!(format, wgpu::IndexFormat::Uint16);
        assert_eq!(bytes, [0, 0, 1, 0, 0xff, 0xff]);
    }

    #[test]
    fn indices_that_dont_are_kept_as_u32() {
        let (format, bytes) = index_bytes(&[1, 65_536, 2]);
        assert_eq!(format, wgpu::IndexFormat::Uint32);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 0]);
    }
}
