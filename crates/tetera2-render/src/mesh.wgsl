// The lit mesh pass (mesh.rs): each entity's clusters, placed relative to the camera, lit by a
// headlight on the side seen, into depth in reversed Z (camera.rs).

struct Frame {
    // The camera's projection: perspective, with no far plane, and depth in reversed Z.
    projection: mat4x4f,
}

struct Entity {
    // From the mesh's coordinates to the camera's: worked out in f64, then cast, so that the GPU
    // never sees a position in the scene's coordinates.
    model_view: mat4x4f,
    // The cofactors of model_view's 3 × 3, which turn its normals.
    normals: mat3x3f,
    // Its colour, in linear light. The fourth is unused.
    colour: vec4f,
}

@group(0) @binding(0) var<uniform> frame: Frame;
// Each entity drawn, at the instance index its draws have.
@group(0) @binding(1) var<storage, read> entities: array<Entity>;

struct Vertex {
    @location(0) position: vec3f,
    // Its normal's octahedral encoding, as snorm16x2 reads it: each from -1 to 1.
    @location(1) octahedral: vec2f,
}

struct Varyings {
    @builtin(position) clip: vec4f,
    // Where it is, in the camera's coordinates.
    @location(0) seen: vec3f,
    // Its normal there, of length 1, or 0 for a transform that flattens it.
    @location(1) normal: vec3f,
    @location(2) @interpolate(flat) colour: vec3f,
}

// Towards the light, in the camera's coordinates: a headlight from above the camera and to its
// left, so that each of a box's three faces in view has a shade of its own.
const LIGHT: vec3f = vec3f(-0.2, 0.35, 1.0);
// What a surface turned from the light keeps of its colour: the light from all around.
const AMBIENT: f32 = 0.2;
// The highlight's strength, and its tightness.
const SPECULAR: f32 = 0.2;
const SHININESS: f32 = 40.0;

// A normal from its octahedral encoding, as tetera2-protocol's docs/protocol.md, Cluster, decodes
// it, before it's normalized.
fn decoded(encoded: vec2f) -> vec3f {
    let z = 1.0 - abs(encoded.x) - abs(encoded.y);
    if z < 0.0 {
        // The protocol's sign of 0 is 1, where WGSL's is 0.
        let signs = select(vec2f(-1.0), vec2f(1.0), encoded >= vec2f(0.0));
        return vec3f((1.0 - abs(encoded.yx)) * signs, z);
    }
    return vec3f(encoded, z);
}

@vertex
fn vertex_main(vertex: Vertex, @builtin(instance_index) index: u32) -> Varyings {
    let entity = entities[index];
    let seen = entity.model_view * vec4f(vertex.position, 1.0);
    let normal = entity.normals * decoded(vertex.octahedral);
    let length = length(normal);
    var out: Varyings;
    out.clip = frame.projection * seen;
    out.seen = seen.xyz;
    out.normal = select(vec3f(0.0), normal / length, length > 0.0);
    out.colour = entity.colour.rgb;
    return out;
}

@fragment
fn fragment_main(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let to_eye = normalize(-in.seen);
    var normal = select(to_eye, normalize(in.normal), dot(in.normal, in.normal) > 0.0);
    // The side seen is the side lit: a back face's normal points away from the eye. A mirrored
    // entity's normals point inward, and its fronts are clockwise, so there the two flips cancel.
    if !front {
        normal = -normal;
    }
    let light = normalize(LIGHT);
    let diffuse = max(dot(normal, light), 0.0);
    let half = normalize(light + to_eye);
    let highlight = select(0.0, pow(max(dot(normal, half), 0.0), SHININESS), diffuse > 0.0);
    let lit = in.colour * (AMBIENT + (1.0 - AMBIENT) * diffuse) + SPECULAR * highlight;
    return vec4f(lit, 1.0);
}
