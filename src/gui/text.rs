//! Vector text. Glyphs are never rasterized: their outlines go into a curve
//! atlas and the renderer computes exact coverage from the curves per pixel
//! (the Slug algorithm, Eric Lengyel), so text is sharp at any size, scale
//! or slant.
//!
//! Shaping is HarfRust; outlines come from Skrifa. Fonts are embedded
//! (`&'static` data).

use std::collections::HashMap;

use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::gui::draw::Rect;

/// Width in texels of both atlas textures. 2048 is the largest texture
/// width every target (WebGL2 and old GL included) guarantees.
pub const ATLAS_WIDTH: u32 = 2048;

/// Bands per glyph per direction, at most. More bands mean fewer curves per
/// pixel but more band data.
const MAX_BANDS: usize = 16;

/// Bands overlap by this much (em) so curves on a boundary land in both.
const BAND_EPSILON: f32 = 1.0 / 1024.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(pub u32);

/// Where one glyph's data lives in the atlas, and how to find its bands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphCurves {
    /// Outline bounds in em units, y up.
    pub em_min: [f32; 2],
    pub em_max: [f32; 2],
    /// Texel of the glyph's band headers: `band_max[1] + 1` horizontal bands
    /// followed by `band_max[0] + 1` vertical bands.
    pub band_loc: [u32; 2],
    /// Highest vertical band index, highest horizontal band index.
    pub band_max: [u32; 2],
    /// Maps em coordinates to band indexes: `em * scale + offset`.
    pub band_scale: [f32; 2],
    pub band_offset: [f32; 2],
}

/// Glyph outlines as quadratic Bezier curves, laid out for the GPU.
///
/// - `curves`: RGBA32F texels. A curve is two texels: (p1, p2), then
///   (p3, unused). Both texels of a curve are on the same row.
/// - `bands`: RG32U texels. Per glyph, a header per band holding (curve
///   count, offset of its list from the glyph's first texel), then the
///   lists: texel coordinates of curves, sorted by descending max x (for
///   horizontal bands) or max y (for vertical bands). Neither a glyph's
///   headers nor any one list crosses a row: the shader indexes along rows.
///
/// Both grow as new glyphs are used; `version` changes whenever they do.
#[derive(Clone, Debug, Default)]
pub struct CurveAtlas {
    pub curves: Vec<[f32; 4]>,
    pub bands: Vec<[u32; 2]>,
    pub glyphs: Vec<GlyphCurves>,
    pub version: u64,
}

/// A quadratic Bezier curve in em units, y up: start, control, end.
type Curve = [[f32; 2]; 3];

impl CurveAtlas {
    fn texel(index: usize) -> [u32; 2] {
        [index as u32 % ATLAS_WIDTH, index as u32 / ATLAS_WIDTH]
    }

    /// Adds a glyph and returns its slot, or `None` if it has no outline.
    fn add(&mut self, curves: &[Curve]) -> Option<u32> {
        if curves.is_empty() {
            return None;
        }
        let mut lo = [f32::MAX; 2];
        let mut hi = [f32::MIN; 2];
        for p in curves.iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }

        // Curve texels, two per curve, never split across a row.
        let mut locs = Vec::with_capacity(curves.len());
        for c in curves {
            if self.curves.len() as u32 % ATLAS_WIDTH == ATLAS_WIDTH - 1 {
                self.curves.push([0.0; 4]);
            }
            locs.push(Self::texel(self.curves.len()));
            self.curves.push([c[0][0], c[0][1], c[1][0], c[1][1]]);
            self.curves.push([c[2][0], c[2][1], 0.0, 0.0]);
        }

        let bands = curves.len().div_ceil(4).clamp(1, MAX_BANDS);
        let span = |k: usize| (hi[k] - lo[k]).max(1e-6);
        let reach = |c: &Curve, k: usize| {
            let v = [c[0][k], c[1][k], c[2][k]];
            (v[0].min(v[1]).min(v[2]), v[0].max(v[1]).max(v[2]))
        };
        // Horizontal bands slice y and list curves for rays along +x; a
        // curve flat in y never crosses such a ray, and vice versa.
        let list = |across: usize, along: usize, i: usize| {
            let band_lo = lo[across] + span(across) * i as f32 / bands as f32 - BAND_EPSILON;
            let band_hi = lo[across] + span(across) * (i + 1) as f32 / bands as f32 + BAND_EPSILON;
            let mut picked: Vec<usize> = (0..curves.len())
                .filter(|&j| {
                    let (min, max) = reach(&curves[j], across);
                    min != max && max >= band_lo && min <= band_hi
                })
                .collect();
            picked.sort_by(|&a, &b| {
                reach(&curves[b], along)
                    .1
                    .total_cmp(&reach(&curves[a], along).1)
            });
            picked
        };
        let lists: Vec<Vec<usize>> = (0..bands)
            .map(|i| list(1, 0, i))
            .chain((0..bands).map(|i| list(0, 1, i)))
            .collect();

        // Headers must sit on one row.
        let headers = 2 * bands;
        if self.bands.len() as u32 % ATLAS_WIDTH + headers as u32 > ATLAS_WIDTH {
            let pad = ATLAS_WIDTH - self.bands.len() as u32 % ATLAS_WIDTH;
            self.bands.extend((0..pad).map(|_| [0, 0]));
        }
        let start = self.bands.len();
        self.bands.extend((0..headers).map(|_| [0, 0]));
        for (h, list) in lists.iter().enumerate() {
            if self.bands.len() as u32 % ATLAS_WIDTH + list.len() as u32 > ATLAS_WIDTH {
                let pad = ATLAS_WIDTH - self.bands.len() as u32 % ATLAS_WIDTH;
                self.bands.extend((0..pad).map(|_| [0, 0]));
            }
            self.bands[start + h] = [list.len() as u32, (self.bands.len() - start) as u32];
            self.bands.extend(list.iter().map(|&j| locs[j]));
        }

        let scale = [bands as f32 / span(0), bands as f32 / span(1)];
        self.glyphs.push(GlyphCurves {
            em_min: lo,
            em_max: hi,
            band_loc: Self::texel(start),
            band_max: [bands as u32 - 1, bands as u32 - 1],
            band_scale: scale,
            band_offset: [-lo[0] * scale[0], -lo[1] * scale[1]],
        });
        self.version += 1;
        Some(self.glyphs.len() as u32 - 1)
    }
}

/// Collects an outline as quadratic curves in em units.
struct CurvePen {
    curves: Vec<Curve>,
    scale: f32,
    start: [f32; 2],
    at: [f32; 2],
}

impl CurvePen {
    fn p(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.scale, y * self.scale]
    }

    fn quad(&mut self, c: [f32; 2], to: [f32; 2]) {
        self.curves.push([self.at, c, to]);
        self.at = to;
    }
}

impl OutlinePen for CurvePen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.p(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        // A line is a quadratic with the end point doubled (Slug's advice).
        let to = self.p(x, y);
        self.quad(to, to);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, to) = (self.p(cx, cy), self.p(x, y));
        self.quad(c, to);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        // Cubic (CFF fonts): split in four, approximate each piece with one
        // quadratic. Error is far under a pixel at UI sizes.
        let p0 = self.at;
        let (p1, p2, p3) = (self.p(cx0, cy0), self.p(cx1, cy1), self.p(x, y));
        let at = |t: f32| {
            let u = 1.0 - t;
            let b = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            [0, 1].map(|k| b[0] * p0[k] + b[1] * p1[k] + b[2] * p2[k] + b[3] * p3[k])
        };
        let tangent = |t: f32| {
            let u = 1.0 - t;
            [0, 1].map(|k| {
                3.0 * (u * u * (p1[k] - p0[k])
                    + 2.0 * u * t * (p2[k] - p1[k])
                    + t * t * (p3[k] - p2[k]))
            })
        };
        for i in 0..4 {
            let (t0, t1) = (i as f32 / 4.0, (i + 1) as f32 / 4.0);
            let (a, b) = (at(t0), at(t1));
            let (da, db) = (tangent(t0), tangent(t1));
            // Control point: where the end tangents meet, approximated by the
            // average of the two tangent-extrapolated points.
            let h = (t1 - t0) / 2.0;
            let c = [0, 1].map(|k| ((a[k] + da[k] * h) + (b[k] - db[k] * h)) / 2.0);
            self.quad(c, b);
        }
    }

    fn close(&mut self) {
        if self.at != self.start {
            let start = self.start;
            self.quad(start, start);
        }
    }
}

struct Face {
    shaper: harfrust::Font,
    outlines: FontRef<'static>,
    location: Location,
    units_per_em: f32,
    /// Em units, y up; descender is negative.
    ascender: f32,
    descender: f32,
    /// Glyph id to atlas slot; `None` for glyphs without an outline.
    slots: HashMap<u32, Option<u32>>,
}

/// A glyph placed in pixels: `origin` is its baseline origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub slot: u32,
    pub origin: [f32; 2],
    pub size: f32,
}

/// The fonts in use and the curve atlas their glyphs go into.
#[derive(Default)]
pub struct Fonts {
    faces: Vec<Face>,
    atlas: CurveAtlas,
    buffer: Option<harfrust::Buffer>,
    /// Reused by `measure`.
    scratch: Vec<PlacedGlyph>,
}

impl Fonts {
    /// Adds a font at a point in its design space, like `[("wght", 900.0)]`.
    /// Returns `None` if the data isn't a font.
    pub fn add(&mut self, data: &'static [u8], variations: &[(&str, f32)]) -> Option<FontId> {
        let outlines = FontRef::new(data).ok()?;
        let location = outlines.axes().location(variations.iter().copied());
        let shaper = harfrust::Font::new(data, 0)?
            .instance_builder()
            .variations(variations.iter().copied())
            .build();
        let metrics = outlines.metrics(Size::unscaled(), &location);
        let units_per_em = metrics.units_per_em as f32;
        self.faces.push(Face {
            shaper,
            outlines,
            location,
            units_per_em,
            ascender: metrics.ascent / units_per_em,
            descender: metrics.descent / units_per_em,
            slots: HashMap::new(),
        });
        Some(FontId(self.faces.len() as u32 - 1))
    }

    pub fn atlas(&self) -> &CurveAtlas {
        &self.atlas
    }

    /// Atlas slot for a glyph, adding its outline on first use.
    fn slot(&mut self, font: FontId, glyph: u32) -> Option<u32> {
        let face = &mut self.faces[font.0 as usize];
        if let Some(&slot) = face.slots.get(&glyph) {
            return slot;
        }
        let mut pen = CurvePen {
            curves: Vec::new(),
            scale: 1.0 / face.units_per_em,
            start: [0.0; 2],
            at: [0.0; 2],
        };
        if let Some(outline) = face.outlines.outline_glyphs().get(GlyphId::new(glyph)) {
            // A broken glyph draws as nothing rather than failing the text.
            let _ = outline.draw(
                DrawSettings::unhinted(Size::unscaled(), &face.location),
                &mut pen,
            );
        }
        let slot = self.atlas.add(&pen.curves);
        face.slots.insert(glyph, slot);
        slot
    }

    /// Advance width of one line of text at `size` pixels per em.
    pub fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        let mut scratch = std::mem::take(&mut self.scratch);
        let width = self.layout(font, size, [0.0, 0.0], text, &mut scratch).w;
        scratch.clear();
        self.scratch = scratch;
        width
    }

    /// Shapes one line of text at `size` pixels per em with its baseline
    /// starting at `origin`, appends the visible glyphs to `out`, and
    /// returns the line's box: advance width by ascender to descender.
    pub fn layout(
        &mut self,
        font: FontId,
        size: f32,
        origin: [f32; 2],
        text: &str,
        out: &mut Vec<PlacedGlyph>,
    ) -> Rect {
        let mut buffer = self.buffer.take().unwrap_or_default();
        buffer.clear();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let face = &self.faces[font.0 as usize];
        let shaper = harfrust::ShaperFont::new(&face.shaper);
        // Shaping only fails on a misused buffer, which this never passes.
        harfrust::shape(&shaper, &mut buffer, harfrust::ShapeOptions::new())
            .expect("fresh buffer shapes");
        let px = size / face.units_per_em;
        let (ascender, descender) = (face.ascender, face.descender);

        let mut pen_x = origin[0];
        let glyphs: Vec<(u32, [f32; 2])> = buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| {
                let at = [
                    pen_x + pos.x_offset as f32 * px,
                    origin[1] - pos.y_offset as f32 * px,
                ];
                pen_x += pos.x_advance as f32 * px;
                (info.glyph_id, at)
            })
            .collect();
        self.buffer = Some(buffer);
        for (glyph, at) in glyphs {
            if let Some(slot) = self.slot(font, glyph) {
                out.push(PlacedGlyph {
                    slot,
                    origin: at,
                    size,
                });
            }
        }
        Rect::new(
            origin[0],
            origin[1] - ascender * size,
            pen_x - origin[0],
            (ascender - descender) * size,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGULAR: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/fonts/Figtree.ttf"
    ));

    #[test]
    fn layout_places_glyphs_left_to_right() {
        let mut fonts = Fonts::default();
        let font = fonts.add(REGULAR, &[("wght", 700.0)]).unwrap();
        let mut glyphs = Vec::new();
        let line = fonts.layout(font, 40.0, [10.0, 100.0], "Solo go", &mut glyphs);
        // The space has no outline.
        assert_eq!(glyphs.len(), 6);
        assert!(glyphs.windows(2).all(|w| w[1].origin[0] > w[0].origin[0]));
        assert!(line.w > 80.0 && line.w < 200.0, "{line:?}");
        assert!(line.y < 100.0 - 25.0 && line.y + line.h > 100.0, "{line:?}");
        // Glyphs are cached: the second "o" reuses the first one's slot.
        assert_eq!(glyphs[1].slot, glyphs[3].slot);
        let version = fonts.atlas().version;
        fonts.layout(font, 20.0, [0.0, 0.0], "Solo", &mut glyphs);
        assert_eq!(fonts.atlas().version, version);
    }

    #[test]
    fn bands_list_every_crossing_curve() {
        let mut fonts = Fonts::default();
        let font = fonts.add(REGULAR, &[]).unwrap();
        let mut glyphs = Vec::new();
        fonts.layout(font, 10.0, [0.0, 0.0], "O", &mut glyphs);
        let atlas = fonts.atlas();
        let g = atlas.glyphs[glyphs[0].slot as usize];
        let start = (g.band_loc[1] * ATLAS_WIDTH + g.band_loc[0]) as usize;
        let bands = g.band_max[1] as usize + 1;
        // An O has two contours, so a ray through its middle crosses four
        // curves; the middle horizontal band must list at least that many.
        let [count, _] = atlas.bands[start + bands / 2];
        assert!(count >= 4, "middle band lists {count} curves");
    }
}
