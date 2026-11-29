// GUI shapes: each instance is one layer (fill, stroke or shadow) of a
// slanted, rounded box drawn as a signed distance field, or one vector glyph
// covered exactly from its Bezier outline, and colored by one paint. Output
// is premultiplied and gamma-encoded, blended in gamma space like gui.wgsl.
//
// The glyph coverage (slug_coverage and its helpers) is ported from the
// Slug reference shaders, Copyright 2017 Eric Lengyel, used under the MIT
// license; see LICENSE-SLUG.txt beside this file.

const MODE_FILL: u32 = 0u;
const MODE_STROKE: u32 = 1u;
const MODE_DROP_SHADOW: u32 = 2u;
const MODE_INNER_SHADOW: u32 = 3u;
const MODE_GLYPH: u32 = 4u;

// Width of the glyph atlas textures: 2048 texels.
const ATLAS_LOG_WIDTH: u32 = 11u;

const PAINT_SOLID: u32 = 0u;
const PAINT_LINEAR: u32 = 1u;
const PAINT_RADIAL: u32 = 2u;
const PAINT_CHECKER: u32 = 3u;

struct Screen {
    // xy size in pixels.
    size: vec4f,
};

@group(0) @binding(0) var<uniform> screen: Screen;
// Glyph curves: per curve, (p1, p2) then (p3, unused), em units, y up.
@group(1) @binding(0) var curve_tex: texture_2d<f32>;
// Glyph bands: per glyph, (count, offset) headers, then curve texel lists.
@group(1) @binding(1) var band_tex: texture_2d<u32>;

struct Instance {
    // xy center, zw half size, in pixels.
    @location(0) box_: vec4f,
    // Top-left, top-right, bottom-right, bottom-left.
    @location(1) radii: vec4f,
    @location(2) params: vec4f,
    @location(3) paint: vec4f,
    @location(4) fade: vec4f,
    @location(5) stops: vec4f,
    @location(6) color0: vec4f,
    @location(7) color1: vec4f,
    @location(8) color2: vec4f,
    @location(9) color3: vec4f,
    // Slant tangent, margin, opacity, rotation.
    @location(10) misc: vec4f,
    // Mode, paint kind, stop count, glyph band texel (x + y << 16).
    @location(11) kinds: vec4u,
    // Glyphs: the text line's box in pixels (x, y, w, h).
    @location(12) extra: vec4f,
};

struct VsOut {
    @builtin(position) clip: vec4f,
    // xy: position relative to the box center before slanting, in pixels,
    // or for glyphs, the em-space position (y up). zw: position in fractions
    // of the paint box (the shape's box, or a glyph's whole text line).
    @location(0) pos: vec4f,
    @location(1) @interpolate(flat) half_size: vec2f,
    @location(2) @interpolate(flat) radii: vec4f,
    @location(3) @interpolate(flat) params: vec4f,
    @location(4) @interpolate(flat) paint: vec4f,
    @location(5) @interpolate(flat) fade: vec4f,
    @location(6) @interpolate(flat) stops: vec4f,
    @location(7) @interpolate(flat) color0: vec4f,
    @location(8) @interpolate(flat) color1: vec4f,
    @location(9) @interpolate(flat) color2: vec4f,
    @location(10) @interpolate(flat) color3: vec4f,
    @location(11) @interpolate(flat) opacity: f32,
    @location(12) @interpolate(flat) kinds: vec4u,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    // Two triangles covering the box plus its margin.
    var corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
        vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
    );
    let slant = inst.misc.x;
    let local = corners[index] * (inst.box_.zw + inst.misc.y);
    // Slant: shear x by height, so the top (negative y) leans right. Then
    // rotate clockwise on screen (y is down).
    let sheared = vec2f(local.x - local.y * slant, local.y);
    let c = cos(inst.misc.w);
    let s = sin(inst.misc.w);
    let pixel = inst.box_.xy + vec2f(c * sheared.x - s * sheared.y, s * sheared.x + c * sheared.y);
    var out: VsOut;
    let ndc = pixel / screen.size.xy * 2.0 - 1.0;
    out.clip = vec4f(ndc.x, -ndc.y, 0.0, 1.0);
    if inst.kinds.x == MODE_GLYPH {
        let em = inst.params.xy + vec2f(local.x, -local.y) * inst.params.z;
        out.pos = vec4f(em, (pixel - inst.extra.xy) / inst.extra.zw);
        out.half_size = inst.extra.zw * 0.5;
    } else {
        out.pos = vec4f(local, (local + inst.box_.zw) / (2.0 * inst.box_.zw));
        out.half_size = inst.box_.zw;
    }
    out.radii = inst.radii;
    out.params = inst.params;
    out.paint = inst.paint;
    out.fade = inst.fade;
    out.stops = inst.stops;
    out.color0 = inst.color0;
    out.color1 = inst.color1;
    out.color2 = inst.color2;
    out.color3 = inst.color3;
    out.opacity = inst.misc.z;
    out.kinds = inst.kinds;
    return out;
}

// Signed distance to a rounded box centered at the origin: negative inside.
fn sd_box(p: vec2f, half_size: vec2f, radii: vec4f) -> f32 {
    let top = select(radii.x, radii.y, p.x > 0.0);
    let bottom = select(radii.w, radii.z, p.x > 0.0);
    let r = min(select(top, bottom, p.y > 0.0), min(half_size.x, half_size.y));
    let q = abs(p) - half_size + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - r;
}

// Abramowitz-Stegun 7.1.26, error under 1.5e-7.
fn erf(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    return sign(x) * (1.0 - poly * exp(-a * a));
}

// Coverage of the inside of a distance field, softened by a Gaussian blur.
// `blur` is the CSS/Figma blur radius, which is two standard deviations.
fn blurred(d: f32, blur: f32, aa: f32) -> f32 {
    if blur < 0.5 {
        return clamp(0.5 - d / aa, 0.0, 1.0);
    }
    let sigma = blur * 0.5;
    return 0.5 - 0.5 * erf(d / (sigma * 1.41421356));
}

fn premul(c: vec4f) -> vec4f {
    return vec4f(c.rgb * c.a, c.a);
}

// Gradient lookup at t, interpolating premultiplied colors like CSS.
fn ramp(in: VsOut, t: f32) -> vec4f {
    var colors = array<vec4f, 4>(premul(in.color0), premul(in.color1), premul(in.color2), premul(in.color3));
    let count = in.kinds.z;
    var out = colors[0];
    for (var i = 1u; i < count; i++) {
        let a = in.stops[i - 1u];
        let b = in.stops[i];
        out = mix(out, colors[i], clamp((t - a) / max(b - a, 1e-5), 0.0, 1.0));
    }
    return out;
}

// The paint's premultiplied color at this point. `uv` is the position in box
// fractions before slanting, (0, 0) top-left.
fn paint(in: VsOut, uv: vec2f) -> vec4f {
    switch in.kinds.y {
        case PAINT_LINEAR: {
            let axis = in.paint.zw - in.paint.xy;
            return ramp(in, dot(uv - in.paint.xy, axis) / max(dot(axis, axis), 1e-8));
        }
        case PAINT_RADIAL: {
            return ramp(in, length((uv - in.paint.xy) / max(in.paint.zw, vec2f(1e-5))));
        }
        case PAINT_CHECKER: {
            let cell = floor((uv * 2.0 * in.half_size + in.paint.yz) / max(in.paint.x, 1e-3));
            let odd = (i32(cell.x) + i32(cell.y)) & 1;
            return premul(select(in.color0, in.color1, odd == 1));
        }
        default: {
            return premul(in.color0);
        }
    }
}

// Which roots of a sample-relative curve cross the ray, from the signs of
// its control points' coordinates across the ray: bits 0 and 8.
fn root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i1 = bitcast<u32>(y1) >> 31u;
    let i2 = bitcast<u32>(y2) >> 30u;
    let i3 = bitcast<u32>(y3) >> 29u;
    var shift = (i2 & 2u) | (i1 & ~2u);
    shift = (i3 & 4u) | (shift & ~4u);
    return (0x2E74u >> shift) & 0x0101u;
}

// x coordinates where the curve crosses y = 0. The quadratic in t is
// a t^2 - 2b t + c with a = p1 - 2 p2 + p3, b = p1 - p2, c = p1. A negative
// discriminant becomes a double root at the extremum.
fn solve_horizontal(p12: vec4f, p3: vec2f) -> vec2f {
    let a = p12.xy - p12.zw * 2.0 + p3;
    let b = p12.xy - p12.zw;
    let d = sqrt(max(b.y * b.y - a.y * p12.y, 0.0));
    var t1 = (b.y - d) / a.y;
    var t2 = (b.y + d) / a.y;
    // Nearly linear: solve -2b t + c = 0.
    if abs(a.y) < 1.0 / 65536.0 {
        t1 = p12.y * 0.5 / b.y;
        t2 = t1;
    }
    return vec2f((a.x * t1 - b.x * 2.0) * t1 + p12.x, (a.x * t2 - b.x * 2.0) * t2 + p12.x);
}

// y coordinates where the curve crosses x = 0.
fn solve_vertical(p12: vec4f, p3: vec2f) -> vec2f {
    let a = p12.xy - p12.zw * 2.0 + p3;
    let b = p12.xy - p12.zw;
    let d = sqrt(max(b.x * b.x - a.x * p12.x, 0.0));
    var t1 = (b.x - d) / a.x;
    var t2 = (b.x + d) / a.x;
    if abs(a.x) < 1.0 / 65536.0 {
        t1 = p12.x * 0.5 / b.x;
        t2 = t1;
    }
    return vec2f((a.y * t1 - b.y * 2.0) * t1 + p12.y, (a.y * t2 - b.y * 2.0) * t2 + p12.y);
}

// The texel `offset` past a glyph's first band texel, wrapping rows.
fn band_texel(glyph: vec2i, offset: u32) -> vec2i {
    var at = vec2i(glyph.x + i32(offset), glyph.y);
    at.y += at.x >> ATLAS_LOG_WIDTH;
    at.x &= (1 << ATLAS_LOG_WIDTH) - 1;
    return at;
}

// Coverage of the pixel at em position `rc` by the glyph's outline (nonzero
// winding): rays along +x and +y each count crossings, weighted by how close
// each crossing is to the pixel, and the two estimates are blended.
fn slug_coverage(in: VsOut, rc: vec2f, ems_per_pixel: vec2f) -> f32 {
    let pixels_per_em = 1.0 / max(ems_per_pixel, vec2f(1e-8));
    let packed = u32(in.params.w);
    let band_max = vec2i(i32(packed % 256u), i32(packed / 256u));
    let band = clamp(vec2i(rc * in.radii.xy + in.radii.zw), vec2i(0), band_max);
    let glyph = vec2i(i32(in.kinds.w & 0xFFFFu), i32(in.kinds.w >> 16u));

    var xcov = 0.0;
    var xwgt = 0.0;
    let hband = textureLoad(band_tex, vec2i(glyph.x + band.y, glyph.y), 0).xy;
    let hloc = band_texel(glyph, hband.y);
    for (var i = 0u; i < hband.x; i++) {
        let curve = vec2i(textureLoad(band_tex, vec2i(hloc.x + i32(i), hloc.y), 0).xy);
        let p12 = textureLoad(curve_tex, curve, 0) - vec4f(rc, rc);
        let p3 = textureLoad(curve_tex, vec2i(curve.x + 1, curve.y), 0).xy - rc;
        // Sorted by descending max x: once a curve is wholly left of the
        // pixel, so are the rest.
        if max(max(p12.x, p12.z), p3.x) * pixels_per_em.x < -0.5 {
            break;
        }
        let code = root_code(p12.y, p12.w, p3.y);
        if code != 0u {
            let r = solve_horizontal(p12, p3) * pixels_per_em.x;
            if (code & 1u) != 0u {
                xcov += saturate(r.x + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(r.x) * 2.0));
            }
            if code > 1u {
                xcov -= saturate(r.y + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(r.y) * 2.0));
            }
        }
    }

    var ycov = 0.0;
    var ywgt = 0.0;
    let vband = textureLoad(band_tex, vec2i(glyph.x + band_max.y + 1 + band.x, glyph.y), 0).xy;
    let vloc = band_texel(glyph, vband.y);
    for (var i = 0u; i < vband.x; i++) {
        let curve = vec2i(textureLoad(band_tex, vec2i(vloc.x + i32(i), vloc.y), 0).xy);
        let p12 = textureLoad(curve_tex, curve, 0) - vec4f(rc, rc);
        let p3 = textureLoad(curve_tex, vec2i(curve.x + 1, curve.y), 0).xy - rc;
        if max(max(p12.y, p12.w), p3.y) * pixels_per_em.y < -0.5 {
            break;
        }
        let code = root_code(p12.x, p12.z, p3.x);
        if code != 0u {
            let r = solve_vertical(p12, p3) * pixels_per_em.y;
            if (code & 1u) != 0u {
                ycov -= saturate(r.x + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(r.x) * 2.0));
            }
            if code > 1u {
                ycov += saturate(r.y + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(r.y) * 2.0));
            }
        }
    }

    let blended = abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0);
    return saturate(max(blended, min(abs(xcov), abs(ycov))));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let a = in.pos.xy;
    let uv = in.pos.zw;
    // Derivatives up front, in uniform control flow.
    let ems_per_pixel = fwidth(a);
    let step_x = dpdx(a);
    let step_y = dpdy(a);
    let d = sd_box(a, in.half_size, in.radii);
    // Screen-space width of one pixel in distance units. Slanted edges stretch
    // the field; this keeps their anti-aliasing one pixel wide.
    let aa = max(fwidth(d), 1e-4);
    let inside = clamp(0.5 - d / aa, 0.0, 1.0);
    // Fills soften with a layer blur.
    var coverage = blurred(d, in.params.z, aa);
    switch in.kinds.x {
        case MODE_STROKE: {
            coverage = clamp(0.5 - (d - in.params.y) / aa, 0.0, 1.0) - clamp(0.5 - (d - in.params.x) / aa, 0.0, 1.0);
        }
        case MODE_DROP_SHADOW: {
            let shadow = sd_box(a - in.params.xy, in.half_size, in.radii) - in.params.w;
            // Hidden under the shape, so translucent fills don't darken.
            coverage = blurred(shadow, in.params.z, aa) * (1.0 - inside);
        }
        case MODE_INNER_SHADOW: {
            let hole = sd_box(a - in.params.xy, in.half_size, in.radii) + in.params.w;
            coverage = inside * (1.0 - blurred(hole, in.params.z, aa));
        }
        case MODE_GLYPH: {
            // A solid glyph with `paint.w` > 0 is dilated by that many pixels
            // (a text shadow's spread, used for outlines): the most coverage
            // anywhere within that radius, sampled on two rings. Each sample
            // keeps its one-pixel filter, so the outline's edge stays
            // anti-aliased instead of stacking up like offset copies do.
            let dilate = select(0.0, in.paint.w, in.kinds.y == PAINT_SOLID);
            if dilate > 0.0 {
                var c = slug_coverage(in, a, ems_per_pixel);
                for (var k = 0u; k < 24u; k++) {
                    let angle = f32(k) * (6.2831853 / 24.0);
                    let dir = step_x * cos(angle) + step_y * sin(angle);
                    c = max(c, slug_coverage(in, a + dir * dilate, ems_per_pixel));
                    if (k & 1u) == 0u {
                        c = max(c, slug_coverage(in, a + dir * (dilate * 0.5), ems_per_pixel));
                    }
                }
                coverage = c;
                break;
            }
            // Four rotated-grid samples per pixel, each with a half-pixel
            // filter: smoother curves and diagonals than one sample.
            let half = ems_per_pixel * 0.5;
            coverage = 0.25 * (slug_coverage(in, a + step_x * -0.125 + step_y * -0.375, half)
                + slug_coverage(in, a + step_x * 0.375 + step_y * -0.125, half)
                + slug_coverage(in, a + step_x * 0.125 + step_y * 0.375, half)
                + slug_coverage(in, a + step_x * -0.375 + step_y * 0.125, half));
        }
        default: {}
    }
    var mask = in.opacity * coverage;
    let fade_axis = in.fade.zw - in.fade.xy;
    let fade_len = dot(fade_axis, fade_axis);
    if fade_len > 0.0 {
        mask *= clamp(dot(uv - in.fade.xy, fade_axis) / fade_len, 0.0, 1.0);
    }
    return paint(in, uv) * mask;
}
