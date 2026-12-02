struct ZoomUniform {
    viewport: vec2<f32>,
    pan: vec2<f32>,
    zoom: f32,
    _pad: vec3<f32>,
};

@group(0) @binding(0)
var<uniform> u: ZoomUniform;

@group(0) @binding(1)
var cap_tex: texture_2d<f32>;

@group(0) @binding(2)
var cap_sampler: sampler;

struct VertexOutput {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOutput {
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
    );
    var uv = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );
    var out: VertexOutput;
    out.pos = vec4<f32>(pos[vid], 0.0, 1.0);
    out.uv = uv[vid];
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let center = vec2<f32>(0.5, 0.5);
    let pan_uv = u.pan / max(u.viewport, vec2<f32>(1.0, 1.0));
    let sample_uv = (in.uv - center - pan_uv) / max(u.zoom, 1.0) + center;

    if (sample_uv.x < 0.0 || sample_uv.x > 1.0 || sample_uv.y < 0.0 || sample_uv.y > 1.0) {
        return vec4<f32>(0.035, 0.04, 0.047, 1.0);
    }
    return textureSample(cap_tex, cap_sampler, sample_uv);
}
