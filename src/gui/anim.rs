//! Springs and keyframe curves for lift, glow and flicker. UI time runs on
//! the wall clock in seconds and `f32`.

/// A damped spring chasing `target`. Underdamped settings overshoot a little
/// and settle, which reads as weight; critically damped ones just glide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    /// Undamped angular frequency, radians per second: higher is snappier.
    pub frequency: f32,
    /// 1 is critically damped; below 1 overshoots.
    pub damping: f32,
}

impl Spring {
    pub const fn new(value: f32, frequency: f32, damping: f32) -> Spring {
        Spring {
            value,
            velocity: 0.0,
            target: value,
            frequency,
            damping,
        }
    }

    /// Advances by `dt` seconds. Substeps keep it stable at any frame rate.
    pub fn step(&mut self, dt: f32) {
        let steps = (dt / (1.0 / 240.0)).ceil().clamp(1.0, 64.0);
        let h = dt / steps;
        let w = self.frequency;
        for _ in 0..steps as u32 {
            let accel = w * w * (self.target - self.value) - 2.0 * self.damping * w * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
    }

    /// Jumps straight to the target, for reduced motion or first frames.
    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 1e-3 && self.velocity.abs() < 1e-3
    }
}

/// A piecewise-linear curve through `(time, value)` keys in increasing time.
/// Before the first key it holds the first value; after the last, the last.
#[derive(Clone, Copy, Debug)]
pub struct Keyframes(pub &'static [(f32, f32)]);

impl Keyframes {
    pub fn sample(&self, t: f32) -> f32 {
        let keys = self.0;
        let Some(&(t0, v0)) = keys.first() else {
            return 0.0;
        };
        if t <= t0 {
            return v0;
        }
        for pair in keys.windows(2) {
            let ((ta, va), (tb, vb)) = (pair[0], pair[1]);
            if t <= tb {
                return va + (vb - va) * ((t - ta) / (tb - ta).max(1e-6));
            }
        }
        keys[keys.len() - 1].1
    }

    pub fn duration(&self) -> f32 {
        self.0.last().map_or(0.0, |k| k.0)
    }
}

/// Smooth ease-out, for one-shot sweeps.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_overshoots_then_settles() {
        let mut s = Spring::new(0.0, 18.0, 0.55);
        s.target = 1.0;
        let mut peak: f32 = 0.0;
        for _ in 0..120 {
            s.step(1.0 / 60.0);
            peak = peak.max(s.value);
        }
        assert!(peak > 1.02 && peak < 1.3, "peak {peak}");
        assert!(s.settled(), "{s:?}");
    }

    #[test]
    fn spring_is_frame_rate_independent() {
        let run = |fps: f32| {
            let mut s = Spring::new(0.0, 18.0, 0.55);
            s.target = 1.0;
            for _ in 0..(fps * 0.2).round() as u32 {
                s.step(1.0 / fps);
            }
            s.value
        };
        assert!(
            (run(30.0) - run(240.0)).abs() < 0.03,
            "{} vs {}",
            run(30.0),
            run(240.0)
        );
    }

    #[test]
    fn keyframes_interpolate_and_hold() {
        const FLICKER: Keyframes = Keyframes(&[(0.0, 0.0), (0.1, 0.9), (0.2, 0.6), (0.4, 1.0)]);
        assert_eq!(FLICKER.sample(-1.0), 0.0);
        assert!((FLICKER.sample(0.05) - 0.45).abs() < 1e-6);
        assert!((FLICKER.sample(0.15) - 0.75).abs() < 1e-6);
        assert_eq!(FLICKER.sample(9.0), 1.0);
        assert_eq!(FLICKER.duration(), 0.4);
    }
}
