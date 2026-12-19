// The test triangle: three corners in clip space, and one colour, which the pipeline sets in linear
// light (triangle.rs).

override red: f32;
override green: f32;
override blue: f32;

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    // Over the centre, where the page's specs read the triangle back, and clear of the corners,
    // where they read the clear colour.
    var corners = array(vec2f(-0.6, -0.5), vec2f(0.6, -0.5), vec2f(0.0, 0.6));
    return vec4f(corners[index], 0.0, 1.0);
}

@fragment
fn fragment_main() -> @location(0) vec4f {
    return vec4f(red, green, blue, 1.0);
}
