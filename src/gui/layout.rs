//! The 1280x720 reference canvas: menus are laid out in its units and scaled
//! to the real window by height, anchored left, so a 16:9 design stretches
//! sensibly to ultrawide and shrinks for smaller windows.

use crate::gui::draw::Rect;

pub const DESIGN_HEIGHT: f32 = 720.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    /// Pixels per design unit.
    pub scale: f32,
    /// Window size in design units; the height is always `DESIGN_HEIGHT`.
    pub size: [f32; 2],
}

impl Canvas {
    pub fn fit(width: f32, height: f32) -> Canvas {
        let scale = height / DESIGN_HEIGHT;
        Canvas {
            scale,
            size: [width / scale, DESIGN_HEIGHT],
        }
    }

    /// Design units to pixels.
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            r.x * self.scale,
            r.y * self.scale,
            r.w * self.scale,
            r.h * self.scale,
        )
    }

    pub fn point(&self, p: [f32; 2]) -> [f32; 2] {
        [p[0] * self.scale, p[1] * self.scale]
    }

    /// Pixels to design units, for pointer input.
    pub fn from_pixels(&self, p: [f32; 2]) -> [f32; 2] {
        [p[0] / self.scale, p[1] / self.scale]
    }
}

/// Whether `p` is inside `rect` slanted by `slant` radians around its
/// center (the same shear the renderer draws).
pub fn slanted_contains(rect: Rect, slant: f32, p: [f32; 2]) -> bool {
    let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let local_y = p[1] - cy;
    let local_x = p[0] - cx + local_y * slant.tan();
    local_x.abs() <= rect.w / 2.0 && local_y.abs() <= rect.h / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_scales_by_height() {
        let c = Canvas::fit(3440.0, 1440.0);
        assert_eq!(c.scale, 2.0);
        assert_eq!(c.size, [1720.0, 720.0]);
        assert_eq!(c.from_pixels(c.point([10.0, 20.0])), [10.0, 20.0]);
    }

    #[test]
    fn slant_moves_the_hit_area() {
        let r = Rect::new(0.0, 0.0, 100.0, 40.0);
        let slant = 0.3f32;
        // Top-left corner leans right: just inside the unslanted box is out.
        assert!(!slanted_contains(r, slant, [1.0, 1.0]));
        assert!(slanted_contains(r, slant, [1.0 + 20.0 * slant.tan(), 1.0]));
        // Bottom-left leans left, past the unslanted edge.
        assert!(slanted_contains(r, slant, [-3.0, 39.0]));
    }
}
