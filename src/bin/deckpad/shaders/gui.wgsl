// GUI: premultiplied-alpha textured triangles in screen pixels. Everything
// stays gamma-encoded; the target is a non-sRGB view, so blending happens in
// gamma space.

struct Screen {
    // xy size in pixels.
    size: vec4f,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
};

@vertex
fn vs_main(@location(0) pos: vec2f, @location(1) uv: vec2f, @location(2) color: vec4f) -> VsOut {
    var out: VsOut;
    let ndc = pos / screen.size.xy * 2.0 - 1.0;
    out.clip = vec4f(ndc.x, -ndc.y, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    return textureSample(tex, samp, in.uv) * in.color;
}
