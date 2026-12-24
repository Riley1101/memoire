// The blur behind backdrops: the dual Kawase filter (Marius Bjørge,
// "Bandwidth-Efficient Rendering", SIGGRAPH 2015). Each step down halves the
// picture, sampling around each texel; each step up doubles it again. The
// more steps, the wider the blur, for little more work.

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;

struct BlurVarying {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle covering the target.
@vertex
fn vs_blur(@builtin(vertex_index) vertex_id: u32) -> BlurVarying {
    let uv = vec2<f32>(f32((vertex_id << 1u) & 2u), f32(vertex_id & 2u));
    var out: BlurVarying;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn sample_source(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t_source, s_source, uv, 0.0);
}

@fragment
fn fs_blur_down(input: BlurVarying) -> @location(0) vec4<f32> {
    // Half a texel of the target, which is half the source.
    let h = 1.0 / vec2<f32>(textureDimensions(t_source, 0));
    var sum = sample_source(input.uv) * 4.0;
    sum += sample_source(input.uv - h);
    sum += sample_source(input.uv + h);
    sum += sample_source(input.uv + vec2<f32>(h.x, -h.y));
    sum += sample_source(input.uv - vec2<f32>(h.x, -h.y));
    return sum / 8.0;
}

@fragment
fn fs_blur_up(input: BlurVarying) -> @location(0) vec4<f32> {
    // Half a texel of the target, which is twice the source.
    let h = 0.25 / vec2<f32>(textureDimensions(t_source, 0));
    var sum = sample_source(input.uv + vec2<f32>(-h.x * 2.0, 0.0));
    sum += sample_source(input.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    sum += sample_source(input.uv + vec2<f32>(0.0, h.y * 2.0));
    sum += sample_source(input.uv + vec2<f32>(h.x, h.y)) * 2.0;
    sum += sample_source(input.uv + vec2<f32>(h.x * 2.0, 0.0));
    sum += sample_source(input.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    sum += sample_source(input.uv + vec2<f32>(0.0, -h.y * 2.0));
    sum += sample_source(input.uv + vec2<f32>(-h.x, -h.y)) * 2.0;
    return sum / 12.0;
}
