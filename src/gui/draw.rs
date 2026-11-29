//! The draw contract between widgets and the renderer, modeled on design
//! tools (Figma's node model): every element is one shape with a stack of
//! fills, strokes and effects. Coordinates are pixels from the top-left, y
//! down. Colors are gamma-encoded sRGB with straight alpha, so values copied
//! from a design tool or the HTML prototypes match.
//!
//! The list is flat and reused between frames: nodes point into shared paint,
//! stroke and effect arrays, so building a frame allocates nothing once warm.

use std::ops::Range;

use crate::gui::text::{FontId, Fonts, PlacedGlyph};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const WHITE: Color = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// Opaque color from `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Color {
        Color {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }

    /// Straight-alpha blend in gamma space, like a CSS transition.
    pub fn lerp(self, other: Color, t: f32) -> Color {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Color {
            r: m(self.r, other.r),
            g: m(self.g, other.g),
            b: m(self.b, other.b),
            a: m(self.a, other.a),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
}

/// Geometry. Every shape is drawn as a distance field, so edges stay crisp
/// at any scale and shadows and glows come almost for free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A rectangle with corner radii (top-left, top-right, bottom-right,
    /// bottom-left), a slant (the angle in radians its sides lean, top to
    /// the right for positive values) and a rotation (radians, clockwise on
    /// screen), both around the rectangle's center. Paints turn with it.
    Box {
        rect: Rect,
        radii: [f32; 4],
        slant: f32,
        rotation: f32,
    },
    /// A line of vector text: `count` glyphs from `DrawList::glyphs`
    /// starting at `first`. `bounds` is the line's box (advance width by
    /// ascender to descender), which paint positions are fractions of.
    /// Takes fills and drop shadows; shadows are not blurred yet, and
    /// strokes and inner shadows are not drawn on text yet.
    Text {
        first: u32,
        count: u32,
        bounds: Rect,
    },
}

impl Shape {
    pub const fn rect(rect: Rect) -> Shape {
        Shape::Box {
            rect,
            radii: [0.0; 4],
            slant: 0.0,
            rotation: 0.0,
        }
    }

    /// Same radius on every corner; half the short side makes a pill or circle.
    pub const fn rounded(rect: Rect, radius: f32) -> Shape {
        Shape::Box {
            rect,
            radii: [radius; 4],
            slant: 0.0,
            rotation: 0.0,
        }
    }

    pub const fn slanted(rect: Rect, slant: f32) -> Shape {
        Shape::Box {
            rect,
            radii: [0.0; 4],
            slant,
            rotation: 0.0,
        }
    }
}

/// Most stops a gradient can have; enough for every design so far, and it
/// keeps a paint fixed-size so it fits in one GPU instance.
pub const MAX_STOPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    /// 0 to 1 along the gradient.
    pub at: f32,
    pub color: Color,
}

impl ColorStop {
    pub const fn new(at: f32, color: Color) -> ColorStop {
        ColorStop { at, color }
    }
}

/// Color stops in increasing order. Colors blend in gamma space with
/// premultiplied alpha, like CSS, so fades to transparent don't go grey.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    stops: [ColorStop; MAX_STOPS],
    len: u8,
}

impl Gradient {
    /// Panics without 1 to `MAX_STOPS` stops.
    pub fn new(stops: &[ColorStop]) -> Gradient {
        assert!(
            (1..=MAX_STOPS).contains(&stops.len()),
            "a gradient takes 1 to {MAX_STOPS} stops"
        );
        let mut out = [stops[0]; MAX_STOPS];
        out[..stops.len()].copy_from_slice(stops);
        Gradient {
            stops: out,
            len: stops.len() as u8,
        }
    }

    pub fn stops(&self) -> &[ColorStop] {
        &self.stops[..self.len as usize]
    }
}

/// What fills a shape or stroke. Positions are fractions of the shape's box
/// before slanting, (0, 0) top-left to (1, 1) bottom-right, so paints lean
/// with the slant like CSS on a skewed element. Image and shader paints come
/// later.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    Linear {
        from: [f32; 2],
        to: [f32; 2],
        gradient: Gradient,
    },
    /// Elliptical: `radius` is per axis, also in box fractions.
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        gradient: Gradient,
    },
    /// Checkerboard of square cells `cell` pixels wide, starting with `a` at
    /// the top-left. Animate `offset` (pixels) to scroll it.
    Checker {
        a: Color,
        b: Color,
        cell: f32,
        offset: [f32; 2],
    },
}

/// Alpha ramp over a fill: transparent at `from`, opaque at `to`, in box
/// fractions. CSS's linear mask-image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub from: [f32; 2],
    pub to: [f32; 2],
}

/// One fill layer, like a paint in Figma's fill stack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub paint: Paint,
    pub opacity: f32,
    pub fade: Option<Fade>,
}

impl From<Paint> for Fill {
    fn from(paint: Paint) -> Fill {
        Fill {
            paint,
            opacity: 1.0,
            fade: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeAlign {
    Inside,
    Center,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub paint: Paint,
    pub width: f32,
    pub align: StrokeAlign,
}

/// Effects on a shape. A glow is a drop shadow with no offset and a light
/// color. Background blur (glass) comes next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Drawn behind the shape and hidden under it, like Figma's default.
    /// `blur` is the blur radius as in CSS and Figma; `spread` grows the
    /// shadow's shape.
    DropShadow {
        color: Color,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
    },
    /// Drawn inside the shape, in from its edges; positive `spread` pushes
    /// it further in.
    InnerShadow {
        color: Color,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
    },
    /// Softens the shape's own fills, as if out of focus: light beams,
    /// haze, bokeh. Not applied to text yet.
    LayerBlur { radius: f32 },
}

/// One element. Its paints are drawn bottom to top in the order: drop
/// shadows, fills, inner shadows, strokes.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub shape: Shape,
    /// Multiplies every layer's alpha. Overlapping layers inside the node
    /// still show through each other; true group opacity needs layers.
    pub opacity: f32,
    pub fills: Range<u32>,
    pub strokes: Range<u32>,
    pub effects: Range<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct DrawList {
    pub nodes: Vec<Node>,
    pub fills: Vec<Fill>,
    pub strokes: Vec<Stroke>,
    pub effects: Vec<Effect>,
    pub glyphs: Vec<PlacedGlyph>,
}

impl DrawList {
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.fills.clear();
        self.strokes.clear();
        self.effects.clear();
        self.glyphs.clear();
    }

    /// Starts a node on top of everything drawn so far.
    pub fn node(&mut self, shape: Shape) -> NodeBuilder<'_> {
        let at = |len: usize| len as u32..len as u32;
        self.nodes.push(Node {
            shape,
            opacity: 1.0,
            fills: at(self.fills.len()),
            strokes: at(self.strokes.len()),
            effects: at(self.effects.len()),
        });
        NodeBuilder { list: self }
    }

    /// Starts a text node: one line at `size` pixels per em, its baseline
    /// starting at `origin`.
    pub fn text(
        &mut self,
        fonts: &mut Fonts,
        font: FontId,
        size: f32,
        origin: [f32; 2],
        text: &str,
    ) -> NodeBuilder<'_> {
        let first = self.glyphs.len() as u32;
        let bounds = fonts.layout(font, size, origin, text, &mut self.glyphs);
        let count = self.glyphs.len() as u32 - first;
        self.node(Shape::Text {
            first,
            count,
            bounds,
        })
    }

    /// Multiplies the opacity of every node from index `start` on, to fade a
    /// whole widget or screen in or out.
    pub fn fade_since(&mut self, start: usize, opacity: f32) {
        for node in &mut self.nodes[start..] {
            node.opacity *= opacity;
        }
    }

    pub fn glyphs(&self, first: u32, count: u32) -> &[PlacedGlyph] {
        &self.glyphs[first as usize..(first + count) as usize]
    }

    pub fn fills(&self, node: &Node) -> &[Fill] {
        &self.fills[node.fills.start as usize..node.fills.end as usize]
    }

    pub fn strokes(&self, node: &Node) -> &[Stroke] {
        &self.strokes[node.strokes.start as usize..node.strokes.end as usize]
    }

    pub fn effects(&self, node: &Node) -> &[Effect] {
        &self.effects[node.effects.start as usize..node.effects.end as usize]
    }
}

/// Adds layers to the node just started. While it lives nothing else can
/// touch the list, so each node's ranges stay contiguous.
pub struct NodeBuilder<'a> {
    list: &'a mut DrawList,
}

impl NodeBuilder<'_> {
    fn node(&mut self) -> &mut Node {
        self.list
            .nodes
            .last_mut()
            .expect("builder always follows a node")
    }

    /// Takes a `Paint` for a plain fill, or a `Fill` for opacity and fade.
    pub fn fill(mut self, fill: impl Into<Fill>) -> Self {
        self.list.fills.push(fill.into());
        self.node().fills.end += 1;
        self
    }

    pub fn stroke(mut self, paint: Paint, width: f32, align: StrokeAlign) -> Self {
        self.list.strokes.push(Stroke {
            paint,
            width,
            align,
        });
        self.node().strokes.end += 1;
        self
    }

    pub fn effect(mut self, effect: Effect) -> Self {
        self.list.effects.push(effect);
        self.node().effects.end += 1;
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.node().opacity = opacity;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_unpacks_channels() {
        let c = Color::hex(0xd9761c);
        assert_eq!(
            [c.r, c.g, c.b, c.a],
            [217.0 / 255.0, 118.0 / 255.0, 28.0 / 255.0, 1.0]
        );
    }

    #[test]
    fn gradient_keeps_only_given_stops() {
        let g = Gradient::new(&[
            ColorStop::new(0.0, Color::WHITE),
            ColorStop::new(1.0, Color::BLACK),
        ]);
        assert_eq!(g.stops().len(), 2);
        assert_eq!(g.stops()[1].color, Color::BLACK);
    }

    #[test]
    #[should_panic]
    fn gradient_rejects_too_many_stops() {
        Gradient::new(&[ColorStop::new(0.0, Color::WHITE); MAX_STOPS + 1]);
    }

    #[test]
    fn builder_keeps_ranges_per_node() {
        let mut list = DrawList::default();
        list.node(Shape::rect(Rect::new(0.0, 0.0, 10.0, 10.0)))
            .fill(Paint::Solid(Color::WHITE))
            .fill(Paint::Solid(Color::BLACK))
            .stroke(Paint::Solid(Color::BLACK), 1.0, StrokeAlign::Inside);
        list.node(Shape::rect(Rect::new(0.0, 0.0, 5.0, 5.0)))
            .fill(Paint::Solid(Color::BLACK))
            .opacity(0.5);
        let (a, b) = (&list.nodes[0], &list.nodes[1]);
        assert_eq!(
            list.fills(a),
            &[
                Paint::Solid(Color::WHITE).into(),
                Paint::Solid(Color::BLACK).into()
            ]
        );
        assert_eq!(list.strokes(a).len(), 1);
        assert_eq!(list.fills(b), &[Paint::Solid(Color::BLACK).into()]);
        assert!(list.strokes(b).is_empty());
        assert_eq!(b.opacity, 0.5);
    }
}
