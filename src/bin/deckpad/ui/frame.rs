//! Public input for the GUI overlay, drawn in submission order:
//! - premultiplied-alpha textured triangles in screen pixels (text atlases,
//!   images, or any tessellating GUI layer like egui), and
//! - distance-field shapes (`GuiShape`), usually lowered from a
//!   `deckpad::gui::draw::DrawList`.
//!
//! Colors are gamma-encoded (sRGB) and blending happens in gamma space, the
//! way design tools, browsers and egui expect, so values copied from a design
//! match and anti-aliased text keeps even edges.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use deckpad::gui::draw::{
    Color, DrawList, Effect, Fill, Gradient, MAX_STOPS, Paint, Rect, Shape, StrokeAlign,
};
use deckpad::gui::text::{CurveAtlas, PlacedGlyph};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GuiVertex {
    /// Pixels from the top-left corner.
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    /// Premultiplied, gamma-encoded RGBA.
    pub color: [u8; 4],
}

impl GuiVertex {
    pub(crate) const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GuiVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
    };
}

/// What a `GuiShape` instance draws. Matches the `MODE_*` constants in
/// `gui_shape.wgsl`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeMode {
    /// `params.z`: layer blur radius.
    Fill = 0,
    /// `params.xy`: the band of signed distance to cover, inner then outer.
    Stroke = 1,
    /// `params`: offset x, offset y, blur radius, spread.
    DropShadow = 2,
    /// `params`: offset x, offset y, blur radius, spread.
    InnerShadow = 3,
    /// A vector glyph, covered from its curves (Slug). `radii`: band scale
    /// xy, band offset zw. `params`: em center xy, em per pixel, band max x
    /// plus 256 times band max y. `glyph`: band header texel, x plus y << 16.
    /// `extra`: the text line's box (x, y, w, h), which paints map onto.
    /// With a solid paint, `paint.w` > 0 dilates the glyph by that many
    /// pixels (text shadow spread, for outlines).
    Glyph = 4,
}

/// How a `GuiShape` is colored. Matches the `PAINT_*` constants in
/// `gui_shape.wgsl`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintKind {
    /// `colors[0]`.
    Solid = 0,
    /// `paint`: from xy, to zw, in box fractions; up to four stops.
    Linear = 1,
    /// `paint`: center xy, radius zw, in box fractions; up to four stops.
    Radial = 2,
    /// `paint`: cell size, offset x, offset y; `colors[0]` and `colors[1]`.
    Checker = 3,
}

/// One distance-field layer: a slanted, rounded box drawn as a fill, stroke
/// or shadow with one paint. Instanced; one draw call covers a run of them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GuiShape {
    pub center: [f32; 2],
    pub half_size: [f32; 2],
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radii: [f32; 4],
    /// Per mode; see `ShapeMode`.
    pub params: [f32; 4],
    /// Per paint kind; see `PaintKind`.
    pub paint: [f32; 4],
    /// Alpha ramp: transparent at xy, opaque at zw, in box fractions. All
    /// zero for none.
    pub fade: [f32; 4],
    /// Gradient stop positions.
    pub stops: [f32; 4],
    /// Straight-alpha, gamma-encoded RGBA, one per stop.
    pub colors: [[f32; 4]; 4],
    /// Tangent of the slant angle (positive leans the top right), the quad's
    /// margin past the box for strokes and shadows, and overall opacity.
    pub slant: f32,
    pub margin: f32,
    pub opacity: f32,
    /// Radians, clockwise on screen, around the center.
    pub rotation: f32,
    pub mode: u32,
    pub paint_kind: u32,
    pub stop_count: u32,
    pub glyph: u32,
    /// Per mode; see `ShapeMode::Glyph`.
    pub extra: [f32; 4],
}

impl GuiShape {
    pub(crate) const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GuiShape>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
            6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Uint32x4,
            12 => Float32x4
        ],
    };

    fn set_paint(&mut self, paint: &Paint) {
        let mut gradient = |kind: PaintKind, geometry: [f32; 4], g: &Gradient| {
            self.paint_kind = kind as u32;
            self.paint = geometry;
            self.stop_count = g.stops().len() as u32;
            for (i, stop) in g.stops().iter().enumerate() {
                self.stops[i] = stop.at;
                self.colors[i] = rgba(stop.color);
            }
        };
        match *paint {
            Paint::Solid(c) => {
                self.paint_kind = PaintKind::Solid as u32;
                self.colors[0] = rgba(c);
            }
            Paint::Linear {
                from,
                to,
                gradient: g,
            } => gradient(PaintKind::Linear, [from[0], from[1], to[0], to[1]], &g),
            Paint::Radial {
                center,
                radius,
                gradient: g,
            } => gradient(
                PaintKind::Radial,
                [center[0], center[1], radius[0], radius[1]],
                &g,
            ),
            Paint::Checker { a, b, cell, offset } => {
                self.paint_kind = PaintKind::Checker as u32;
                self.paint = [cell, offset[0], offset[1], 0.0];
                self.colors[0] = rgba(a);
                self.colors[1] = rgba(b);
            }
        }
    }
}

// `colors` and the shader hold exactly this many stops. (A literal length:
// using the foreign constant there crashes rustc 1.94 with broken MIR.)
const _: () = assert!(MAX_STOPS == 4);

fn rgba(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GuiTextureId(pub(crate) u32);

impl GuiTextureId {
    /// A 1x1 white texture, for untextured shapes.
    pub const WHITE: GuiTextureId = GuiTextureId(0);
}

/// Pixel rectangle; drawing outside it is discarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl ClipRect {
    pub const FULL: ClipRect = ClipRect {
        x: 0,
        y: 0,
        width: u32::MAX,
        height: u32::MAX,
    };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuiBatch {
    /// Range into `GuiFrame::indices`.
    Triangles {
        texture: GuiTextureId,
        indices: Range<u32>,
    },
    /// Range into `GuiFrame::shapes`.
    Shapes { instances: Range<u32> },
}

#[derive(Clone, Debug)]
pub struct GuiDraw {
    pub clip: ClipRect,
    pub batch: GuiBatch,
}

#[derive(Clone, Debug, Default)]
pub struct GuiFrame {
    pub vertices: Vec<GuiVertex>,
    pub indices: Vec<u32>,
    pub shapes: Vec<GuiShape>,
    pub draws: Vec<GuiDraw>,
}

impl GuiFrame {
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.shapes.clear();
        self.draws.clear();
    }

    /// Solid rectangle. `color` is premultiplied, gamma-encoded RGBA.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        self.quad(
            GuiTextureId::WHITE,
            ClipRect::FULL,
            [x, y, w, h],
            [0.0, 0.0, 1.0, 1.0],
            color,
        );
    }

    /// Textured rectangle. `uv` is `[u0, v0, u1, v1]`.
    pub fn quad(
        &mut self,
        texture: GuiTextureId,
        clip: ClipRect,
        rect: [f32; 4],
        uv: [f32; 4],
        color: [u8; 4],
    ) {
        let [x, y, w, h] = rect;
        let base = self.vertices.len() as u32;
        let v = |px, py, u, v| GuiVertex {
            pos: [px, py],
            uv: [u, v],
            color,
        };
        self.vertices.extend([
            v(x, y, uv[0], uv[1]),
            v(x + w, y, uv[2], uv[1]),
            v(x + w, y + h, uv[2], uv[3]),
            v(x, y + h, uv[0], uv[3]),
        ]);
        let start = self.indices.len() as u32;
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        let end = self.indices.len() as u32;
        match self.draws.last_mut() {
            Some(GuiDraw {
                clip: c,
                batch:
                    GuiBatch::Triangles {
                        texture: t,
                        indices,
                    },
            }) if *t == texture && *c == clip && indices.end == start => indices.end = end,
            _ => self.draws.push(GuiDraw {
                clip,
                batch: GuiBatch::Triangles {
                    texture,
                    indices: start..end,
                },
            }),
        }
    }

    /// One distance-field layer on top of everything so far.
    pub fn shape(&mut self, clip: ClipRect, shape: GuiShape) {
        let at = self.shapes.len() as u32;
        self.shapes.push(shape);
        match self.draws.last_mut() {
            Some(GuiDraw {
                clip: c,
                batch: GuiBatch::Shapes { instances },
            }) if *c == clip && instances.end == at => instances.end += 1,
            _ => self.draws.push(GuiDraw {
                clip,
                batch: GuiBatch::Shapes {
                    instances: at..at + 1,
                },
            }),
        }
    }

    /// Lowers a widget draw list into shape layers: per node, drop shadows,
    /// then fills, inner shadows and strokes. `atlas` holds the outlines of
    /// the list's glyphs; upload the same atlas with `Renderer::upload_glyphs`.
    pub fn draw_list(&mut self, list: &DrawList, atlas: &CurveAtlas) {
        for node in &list.nodes {
            let (rect, radii, slant, rotation) = match node.shape {
                Shape::Box {
                    rect,
                    radii,
                    slant,
                    rotation,
                } => (rect, radii, slant, rotation),
                Shape::Text {
                    first,
                    count,
                    bounds,
                } => {
                    self.text(list, node, list.glyphs(first, count), bounds, atlas);
                    continue;
                }
            };
            let base = GuiShape {
                center: [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0],
                half_size: [rect.w / 2.0, rect.h / 2.0],
                radii,
                slant: slant.tan(),
                margin: 1.0,
                opacity: node.opacity,
                rotation,
                mode: ShapeMode::Fill as u32,
                ..GuiShape::zeroed()
            };
            // Shadow offsets are on screen; the shader works in the shape's
            // own (rotated) frame.
            let (sin, cos) = rotation.sin_cos();
            let shadow = |mode: ShapeMode, c: Color, offset: [f32; 2], blur: f32, spread: f32| {
                let offset = [
                    cos * offset[0] + sin * offset[1],
                    -sin * offset[0] + cos * offset[1],
                ];
                let mut s = GuiShape {
                    params: [offset[0], offset[1], blur, spread],
                    mode: mode as u32,
                    // A Gaussian is invisible past about three sigma (1.5 radii).
                    margin: 1.0
                        + blur * 1.5
                        + spread.max(0.0)
                        + offset[0].abs().max(offset[1].abs()),
                    ..base
                };
                s.set_paint(&Paint::Solid(c));
                s
            };
            for effect in list.effects(node) {
                if let &Effect::DropShadow {
                    color: c,
                    offset,
                    blur,
                    spread,
                } = effect
                {
                    self.shape(
                        ClipRect::FULL,
                        shadow(ShapeMode::DropShadow, c, offset, blur, spread),
                    );
                }
            }
            let blur = list.effects(node).iter().fold(0.0f32, |b, e| match *e {
                Effect::LayerBlur { radius } => b.max(radius),
                _ => b,
            });
            for &Fill {
                paint,
                opacity,
                fade,
            } in list.fills(node)
            {
                let mut s = GuiShape {
                    opacity: node.opacity * opacity,
                    params: [0.0, 0.0, blur, 0.0],
                    margin: 1.0 + blur * 1.5,
                    ..base
                };
                s.set_paint(&paint);
                if let Some(f) = fade {
                    s.fade = [f.from[0], f.from[1], f.to[0], f.to[1]];
                }
                self.shape(ClipRect::FULL, s);
            }
            for effect in list.effects(node) {
                if let &Effect::InnerShadow {
                    color: c,
                    offset,
                    blur,
                    spread,
                } = effect
                {
                    self.shape(
                        ClipRect::FULL,
                        shadow(ShapeMode::InnerShadow, c, offset, blur, spread),
                    );
                }
            }
            for stroke in list.strokes(node) {
                let w = stroke.width;
                let (inner, outer) = match stroke.align {
                    StrokeAlign::Inside => (-w, 0.0),
                    StrokeAlign::Center => (-w / 2.0, w / 2.0),
                    StrokeAlign::Outside => (0.0, w),
                };
                let mut s = GuiShape {
                    params: [inner, outer, 0.0, 0.0],
                    mode: ShapeMode::Stroke as u32,
                    margin: 1.0 + outer,
                    ..base
                };
                s.set_paint(&stroke.paint);
                self.shape(ClipRect::FULL, s);
            }
        }
    }
}

impl GuiFrame {
    fn text(
        &mut self,
        list: &DrawList,
        node: &deckpad::gui::draw::Node,
        glyphs: &[PlacedGlyph],
        bounds: Rect,
        atlas: &CurveAtlas,
    ) {
        let glyph = |p: &PlacedGlyph, offset: [f32; 2], opacity: f32| {
            let g = &atlas.glyphs[p.slot as usize];
            let s = p.size;
            let (x0, x1) = (p.origin[0] + g.em_min[0] * s, p.origin[0] + g.em_max[0] * s);
            // Em space is y up; pixels are y down.
            let (y0, y1) = (p.origin[1] - g.em_max[1] * s, p.origin[1] - g.em_min[1] * s);
            let em_center = [
                (g.em_min[0] + g.em_max[0]) / 2.0,
                (g.em_min[1] + g.em_max[1]) / 2.0,
            ];
            GuiShape {
                center: [(x0 + x1) / 2.0 + offset[0], (y0 + y1) / 2.0 + offset[1]],
                half_size: [(x1 - x0) / 2.0, (y1 - y0) / 2.0],
                radii: [
                    g.band_scale[0],
                    g.band_scale[1],
                    g.band_offset[0],
                    g.band_offset[1],
                ],
                params: [
                    em_center[0],
                    em_center[1],
                    1.0 / s,
                    (g.band_max[0] + 256 * g.band_max[1]) as f32,
                ],
                margin: 1.0,
                opacity,
                mode: ShapeMode::Glyph as u32,
                glyph: g.band_loc[0] | g.band_loc[1] << 16,
                extra: [
                    bounds.x + offset[0],
                    bounds.y + offset[1],
                    bounds.w,
                    bounds.h,
                ],
                ..GuiShape::zeroed()
            }
        };
        for effect in list.effects(node) {
            if let &Effect::DropShadow {
                color: c,
                offset,
                spread,
                ..
            } = effect
            {
                // Spread grows the glyph: the shader dilates it by
                // `paint.w` pixels, and the quad grows to fit.
                let spread = spread.max(0.0);
                for p in glyphs {
                    let mut s = glyph(p, offset, node.opacity);
                    s.set_paint(&Paint::Solid(c));
                    s.paint[3] = spread;
                    s.margin += spread;
                    self.shape(ClipRect::FULL, s);
                }
            }
        }
        for &Fill {
            paint,
            opacity,
            fade,
        } in list.fills(node)
        {
            for p in glyphs {
                let mut s = glyph(p, [0.0; 2], node.opacity * opacity);
                s.set_paint(&paint);
                if let Some(f) = fade {
                    s.fade = [f.from[0], f.from[1], f.to[0], f.to[1]];
                }
                self.shape(ClipRect::FULL, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckpad::gui::draw::Rect;

    #[test]
    fn layers_lower_in_paint_order() {
        let mut list = DrawList::default();
        list.node(Shape::rect(Rect::new(0.0, 0.0, 10.0, 10.0)))
            .stroke(Paint::Solid(Color::WHITE), 2.0, StrokeAlign::Outside)
            .effect(Effect::InnerShadow {
                color: Color::BLACK,
                offset: [0.0, 1.0],
                blur: 2.0,
                spread: 0.0,
            })
            .fill(Paint::Solid(Color::WHITE))
            .effect(Effect::DropShadow {
                color: Color::BLACK,
                offset: [0.0, 4.0],
                blur: 8.0,
                spread: 0.0,
            });
        let mut frame = GuiFrame::default();
        frame.draw_list(&list, &CurveAtlas::default());
        let modes: Vec<u32> = frame.shapes.iter().map(|s| s.mode).collect();
        let expected = [
            ShapeMode::DropShadow,
            ShapeMode::Fill,
            ShapeMode::InnerShadow,
            ShapeMode::Stroke,
        ];
        assert_eq!(modes, expected.map(|m| m as u32));
        // All four share one instanced draw.
        assert_eq!(frame.draws.len(), 1);
        assert_eq!(frame.shapes[3].params[..2], [0.0, 2.0]);
    }
}
