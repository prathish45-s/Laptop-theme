#[derive(Default)]
pub struct Spring {
    pub x: f32,
    v: f32,
}
pub const HOVER: f32 = 33.;
pub const SLIDE: f32 = 26.;

#[derive(Default)]
pub struct Frame {
    pub active: bool,
    pub motion: bool,
    pub dt: f32,
}

impl Frame {
    // Exact critically damped solution with unit mass, k = rate², c = 2 * rate.
    pub fn step(&mut self, s: &mut Spring, target: f32, rate: f32) -> f32 {
        let t = self.dt.clamp(0., 1. / 30.);
        let offset = s.x - target;
        let j = s.v + rate * offset;
        let decay = (-rate * t).exp();
        s.x = target + (offset + j * t) * decay;
        s.v = (s.v - rate * j * t) * decay;
        if !self.motion || ((s.x - target).abs() < 0.05 && s.v.abs() < 0.05) {
            s.x = target;
            s.v = 0.;
        } else {
            self.active = true;
        }
        s.x
    }
}

pub fn bell(distance: f32, radius: f32) -> f32 {
    if distance.abs() >= radius {
        return 0.;
    }
    0.5 + 0.5 * (std::f32::consts::PI * distance / radius).cos()
}

// 135² / (2 * 520) < 18 DIPs, including a frame of rounding margin.
pub const BOUNCE_HEADROOM: f32 = 18.;
#[derive(Default)]
pub struct Bounce {
    pub y: f32,
    velocity: f32,
    remaining: f32,
}
impl Bounce {
    pub fn launch(&mut self) {
        self.y = 0.;
        self.remaining = 4.;
        self.velocity = 135.;
    }
    pub fn advance(&mut self, frame: &mut Frame, running: bool) -> f32 {
        let t = frame.dt.clamp(0., 1. / 30.);
        self.remaining -= t;
        if !frame.motion || running || self.remaining <= 0. {
            self.remaining = 0.;
            self.y = 0.;
            self.velocity = 0.;
        } else {
            self.y += self.velocity * t - 260. * t * t;
            self.velocity -= 520. * t;
            if self.y <= 0. && self.velocity < 0. {
                self.y = 0.;
                self.velocity = (-self.velocity * 0.83).max(68.);
            }
            frame.active = true;
        }
        self.y
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_spring_sleeps() {
        let mut s = Spring::default();
        let mut f = Frame {
            dt: 1.,
            motion: true,
            active: false,
        };
        assert!(f.step(&mut s, 100., HOVER) < 50.);
        let x = s.x;
        f.dt = 0.;
        assert_eq!(f.step(&mut s, 0., HOVER), x);
        f.dt = 1. / 144.;
        for _ in 0..200 {
            f.active = false;
            f.step(&mut s, 0., HOVER);
        }
        assert!(!f.active);
        assert_eq!(s.x, 0.);
    }
    #[test]
    fn launch_has_bounded_headroom_even_on_retrigger() {
        let mut b = Bounce::default();
        let mut f = Frame {
            motion: true,
            ..Default::default()
        };
        for i in 0..900 {
            if i % 47 == 0 {
                b.launch();
                f.dt = 0.;
                assert_eq!(b.advance(&mut f, false), 0.);
            }
            f.dt = 1. / 144.;
            assert!((0.0..=BOUNCE_HEADROOM).contains(&b.advance(&mut f, false)));
        }
    }
    #[test]
    fn symmetric_bell() {
        assert_eq!(bell(0., 10.), 1.);
        assert_eq!(bell(-3., 10.), bell(3., 10.));
        assert_eq!(bell(10., 10.), 0.);
    }
    #[test]
    fn reduced_motion_and_launch_timeout_stop_frames() {
        let mut frame = Frame {
            dt: 1. / 120.,
            motion: false,
            active: false,
        };
        let mut spring = Spring::default();
        assert_eq!(frame.step(&mut spring, 1., SLIDE), 1.);
        assert!(!frame.active);
        let mut b = Bounce::default();
        b.launch();
        frame.motion = true;
        assert!(b.advance(&mut frame, false) > 0.);
        assert_eq!(b.advance(&mut frame, true), 0.);
        b.launch();
        for _ in 0..500 {
            frame.active = false;
            b.advance(&mut frame, false);
        }
        assert!(!frame.active);
        assert_eq!(b.y, 0.);
    }
}
