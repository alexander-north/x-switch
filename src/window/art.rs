//! A small, self-contained backdrop. Coordinates are in 96 dpi units.
use super::WIDTH;

pub const BG: u32 = 0x201c1c;
pub const CREAM: u32 = 0xffefdd;
pub const MUTED: u32 = 0xc2ada3;

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = (t.clamp(0., 1.) * 256.) as u32;
    let blend = |mask| (((a & mask) * (256 - t) + (b & mask) * t) >> 8) & mask;
    blend(0xff00ff) | blend(0xff00)
}

pub struct Image {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    scale: f32,
}

impl Image {
    pub fn new(width: i32, height: i32, scale: f32) -> Self {
        Self {
            pixels: vec![BG; (width * height) as usize],
            width,
            height,
            scale,
        }
    }

    /// Draw a rounded rectangle with one physical pixel of edge smoothing.
    pub fn panel(&mut self, rect: [f32; 4], r: f32, top: u32, bottom: u32) {
        let [x, y, w, h] = rect;
        let s = self.scale;
        for j in ((y * s).floor() as i32).max(0)..(((y + h) * s).ceil() as i32).min(self.height) {
            let fy = (j as f32 + 0.5) / s - y;
            let c = mix(top, bottom, fy / h);
            let dy = (r - fy.min(h - fy)).max(0.);
            let inset = r - (r * r - dy * dy).max(0.).sqrt();
            for i in ((x * s).floor() as i32).max(0)..(((x + w) * s).ceil() as i32).min(self.width)
            {
                let fx = (i as f32 + 0.5) / s - x;
                let coverage = (fx.min(w - fx) - inset) * s + 0.5;
                let pixel = &mut self.pixels[(j * self.width + i) as usize];
                *pixel = mix(*pixel, c, coverage);
            }
        }
    }

    pub fn solid(&mut self, rect: [f32; 4], r: f32, c: u32) {
        self.panel(rect, r, c, c)
    }

    // Let the same hills fade into the page title.
    pub fn horizon(&mut self, night: bool) {
        let s = self.scale;
        for j in 0..((78. * s) as i32).min(self.height) {
            let y = j as f32 / s;
            for i in (192. * s) as i32..self.width {
                let x = i as f32 / s;
                let fade = ((x - 192.) / 140.).clamp(0., 1.) * ((78. - y) / 24.).clamp(0., 1.);
                let sky = landscape(night, x, (x - 326.) / 68., y / 68., 75., s);
                self.pixels[(j * self.width + i) as usize] = mix(BG, sky, fade);
            }
        }
        for (x, y) in [
            (292., 15.),
            (308., 21.),
            (357., 28.),
            (373., 12.),
            (271., 25.),
            (342., 9.),
        ] {
            self.solid([x, y, 1.7, 1.7], 0.85, CREAM)
        }
    }

    /// One continuous landscape across the screens. Switch to moonlight on the other input.
    pub fn panorama(&mut self, count: usize, night: bool) {
        let s = self.scale;
        let centre = WIDTH as f32 / 2.;
        let halo = if night { 0x5e458b } else { 0x874832 };
        for j in 0..self.height.min((144. * s) as i32) {
            for i in 0..self.width {
                let x = ((i as f32 / s) - centre) / 165.;
                let y = ((j as f32 / s) - 67.) / 76.;
                let strength = (1. - x * x - y * y).max(0.);
                self.pixels[(j * self.width + i) as usize] =
                    mix(BG, halo, strength * strength * 0.73);
            }
        }
        let n = count.clamp(1, 4);
        let w = match n {
            1 => 154.,
            2 => 132.,
            3 => 105.,
            _ => 79.,
        };
        let h = w * 0.57;
        let start = centre - ((w + 7.) * n as f32 - 7.) / 2.;
        let sun = if n.is_multiple_of(2) {
            centre - 0.38 * w
        } else {
            centre
        };
        for k in 0..n {
            let x = start + (w + 7.) * k as f32;
            let y = 63. - h / 2.;
            self.solid([x + 6., y + h + 13., w - 12., 2.], 1., 0x251e21);
            self.panel(
                [x + w * 0.45, y + h - 1., w * 0.1, 13.],
                1.,
                0x3d3435,
                0xb8a39a,
            );
            self.panel(
                [x + w * 0.32, y + h + 10., w * 0.36, 3.],
                1.5,
                0xe4cfc1,
                0x786760,
            );
            let rim = if night { 0xc2b2ec } else { 0xffce98 };
            self.panel([x, y, w, h], 5., rim, 0x8f776e);
            self.solid([x + 1., y + 1., w - 2., h - 2.], 4., 0x211b20);
            let edge = x + 3.;
            let top = y + 3.;
            for i in (edge * s).round() as i32..((x + w - 3.) * s).round() as i32 {
                let u = i as f32 / s;
                let dx = (u - sun) / (h - 7.);
                for j in (top * s).round() as i32..((y + h - 4.) * s).round() as i32 {
                    let v = (j as f32 / s - top) / (h - 7.);
                    let sky = landscape(night, u, dx, v, h, s);
                    if i >= 0 && i < self.width && j >= 0 && j < self.height {
                        self.pixels[(j * self.width + i) as usize] = sky;
                    }
                }
            }
            for a in 0..9 {
                let px = x + 7. + (a * 37 + k * 17) as f32 % (w - 14.);
                let py = y + 6. + (a * 13 + k * 7) as f32 % (h * 0.32);
                let size = if a % 3 == 0 { 1.6 } else { 1. };
                self.solid([px, py, size, size], size * 0.5, 0xffecd3);
            }
            self.solid([x + w - 9., y + h - 3., 2.5, 1.], 0.5, rim);
        }
        // A few echoes of the light beyond the bezels.
        for (x, y, r) in [
            (84., 19., 1.),
            (306., 22., 0.9),
            (115., 104., 0.8),
            (289., 101., 1.2),
            (61., 97., 0.7),
            (239., 15., 0.8),
        ] {
            self.solid([x, y, r * 2., r * 2.], r, mix(halo, CREAM, 0.69));
        }
    }
}

fn landscape(night: bool, u: f32, dx: f32, v: f32, h: f32, s: f32) -> u32 {
    let ridge = |a: f32| {
        0.08 * (u * 0.052 + a).sin() + 0.04 * (u * 0.132 + a).cos() + 0.018 * (u * 0.315 + a).sin()
    };
    let hills = [
        0.58 + ridge(1.),
        0.69 + ridge(2.6),
        0.81 + ridge(4.),
        0.94 + ridge(6.),
    ];
    let colors = if night {
        [0x605495, 0x454174, 0x302f58, 0x1a1e3c]
    } else {
        [0xe88059, 0xbb5054, 0x70384c, 0x3e283e]
    };
    let d = dx.hypot(v - 0.4);
    let mut sky = if night {
        mix(0x221e55, 0xea9ddd, v * 1.35)
    } else {
        mix(0xb64950, 0xffbe76, v * 1.7)
    };
    sky = mix(
        sky,
        if night { 0xc2b9ff } else { 0xffefac },
        (1. - d * 0.7).max(0.).powi(3),
    );
    let light = (0.185 - d) * (h - 7.) * s + 0.5;
    let crescent = if night {
        ((dx - 0.084).hypot(v - 0.335) - 0.16) * (h - 7.) * s + 0.5
    } else {
        1.
    };
    sky = mix(sky, 0xfff5ce, light.min(crescent));
    for (horizon, color) in hills.iter().zip(colors) {
        sky = mix(sky, color, (v - horizon) * h * s + 0.5);
    }
    sky
}
