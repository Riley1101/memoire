
// --- backdrops --- //
//
// Storage-buffer backends only: concatenated after `shaders_storage.wgsl`.
// What was drawn before the backdrop, already blurred by `shaders_blur.wgsl`
// into the texture at group 2, shown through a rounded rectangle.

struct Backdrop {
    order: u32,
    blur_radius: f32,
    bounds: Bounds,
    corner_radii: Corners,
    content_mask: Bounds,
    saturation: f32,
    opacity: f32,
}

@group(1) @binding(0) var<storage, read> b_backdrops: array<Backdrop>;

struct BackdropVarying {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) backdrop_id: u32,
}

@vertex
fn vs_backdrop(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> BackdropVarying {
    let backdrop = b_backdrops[instance_id];
    let unit_vertex = vec2<f32>(f32(vertex_id & 1u), 0.5 * f32(vertex_id & 2u));
    let clipped = clip_to_mask(unit_vertex, backdrop.bounds, backdrop.content_mask);

    var out = BackdropVarying();
    out.position = to_device_position_impl(clipped.position);
    out.backdrop_id = instance_id;
    return out;
}

@fragment
fn fs_backdrop(input: BackdropVarying) -> @location(0) vec4<f32> {
    let backdrop = b_backdrops[input.backdrop_id];
    let uv = input.position.xy / globals.viewport_size;
    var color = textureSampleLevel(t_sprite, s_sprite, uv, 0.0).rgb;
    // Saturation as CSS `saturate()` does it: away from the grey of the same
    // luminance.
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = clamp(mix(vec3<f32>(luma), color, backdrop.saturation), vec3<f32>(0.0), vec3<f32>(1.0));
    let distance = quad_sdf(input.position.xy, backdrop.bounds, backdrop.corner_radii);
    let alpha = saturate(0.5 - distance) * backdrop.opacity;
    return blend_color(vec4<f32>(color, 1.0), alpha);
}
