//! Measures how far the picture moved between two frames. The camera reports its angle late and in
//! uneven steps, which would shake a zoomed picture. The frames themselves are exact.
use super::*;
/// A small gray copy of a frame.
pub struct Small {
    w: usize,
    h: usize,
    data: Vec<u8>,
}
const BLOCK: usize = 24;
const REACH: (i32, i32) = (12, 9);
impl Small {
    pub fn new(p: &video::Pic) -> Self {
        let f = (p.w / 288).max(1);
        let (w, h) = (p.w / f, p.h / f);
        let mut data = vec![0; w * h];
        let mut sums = vec![0u32; w];
        for (y, out) in data.chunks_exact_mut(w).enumerate() {
            sums.fill(0);
            for row in p.data[y * f * p.w..(y + 1) * f * p.w].chunks_exact(p.w) {
                for (s, c) in sums.iter_mut().zip(row.chunks_exact(f)) {
                    *s += c.iter().map(|&v| v as u32).sum::<u32>();
                }
            }
            for (o, s) in out.iter_mut().zip(&sums) {
                *o = (s / (f * f) as u32) as u8;
            }
        }
        Self { w, h, data }
    }
    fn block(&self, x: usize, y: usize) -> impl Iterator<Item = &[u8]> {
        (y..y + BLOCK).map(move |r| &self.data[r * self.w + x..r * self.w + x + BLOCK])
    }
    fn cost(&self, x: usize, y: usize, to: &Self, u: usize, v: usize) -> u32 {
        self.block(x, y)
            .zip(to.block(u, v))
            .map(|(a, b)| {
                a.iter()
                    .zip(b)
                    .map(|(&p, &q)| (p as i32 - q as i32).pow(2) as u32)
                    .sum::<u32>()
            })
            .sum()
    }
    /// The movement of the scene from this frame to `next` in picture widths and heights.
    /// `guess` is the last movement. `None` if too few parts of the picture agree.
    pub fn shift(&self, next: &Self, guess: Point) -> Option<Point> {
        if (self.w, self.h) != (next.w, next.h) {
            return None;
        }
        let (w, h) = (self.w as i32, self.h as i32);
        let start = (
            (guess.0 * w as f32).round() as i32,
            (guess.1 * h as f32).round() as i32,
        );
        let mut votes: Vec<Point> = Vec::new();
        for y in (6..self.h - BLOCK - 6).step_by(30) {
            for x in (6..self.w - BLOCK - 6).step_by(32) {
                // The logo and the date stay in place while the scene moves.
                let left = x * 100 < self.w * 30;
                if left && (y < self.h * 7 / 100 || (y + BLOCK) * 100 > self.h * 86) {
                    continue;
                }
                // Flat walls cannot show a movement.
                let (mut lo, mut hi) = (255, 0);
                for v in self.block(x, y).flatten() {
                    (lo, hi) = (lo.min(*v), hi.max(*v));
                }
                if hi - lo < 9 {
                    continue;
                }
                let at = |dx: i32, dy: i32| {
                    let (u, v) = (x as i32 + dx, y as i32 + dy);
                    let ok = u >= 0 && v >= 0 && u + BLOCK as i32 <= w && v + BLOCK as i32 <= h;
                    ok.then(|| self.cost(x, y, next, u as usize, v as usize))
                };
                let mut best = (u32::MAX, 0, 0);
                for dy in start.1 - REACH.1..=start.1 + REACH.1 {
                    for dx in start.0 - REACH.0..=start.0 + REACH.0 {
                        if let Some(c) = at(dx, dy) {
                            best = best.min((c, dx, dy));
                        }
                    }
                }
                let (c, dx, dy) = best;
                let fine = |a: Option<u32>, b: Option<u32>| -> Option<f32> {
                    let (a, b, c) = (a? as f32, b? as f32, c as f32);
                    let bend = a + b - 2. * c;
                    // Without a clear minimum the block slides along an edge.
                    (bend > 120.).then(|| ((a - b) / (2. * bend)).clamp(-0.5, 0.5))
                };
                let sx = fine(at(dx - 1, dy), at(dx + 1, dy));
                let sy = fine(at(dx, dy - 1), at(dx, dy + 1));
                if let (Some(sx), Some(sy)) = (sx, sy) {
                    votes.push((dx as f32 + sx, dy as f32 + sy));
                }
            }
        }
        // The background moves as one. A walking person covers fewer blocks and moves differently.
        let close = |a: &Point, b: &Point| (a.0 - b.0).abs() < 0.7 && (a.1 - b.1).abs() < 0.7;
        let count = |v: &Point| votes.iter().filter(|o| close(v, o)).count();
        let lead = votes.iter().max_by_key(|v| count(v))?;
        let group: Vec<_> = votes.iter().filter(|o| close(lead, o)).collect();
        if group.len() < 4 || group.len() * 4 < votes.len() {
            return None;
        }
        // Blocks at the border of a person are a little off. The median ignores them.
        let middle = |axis: fn(&Point) -> f32| {
            let mut v: Vec<f32> = group.iter().map(|p| axis(p)).collect();
            v.sort_by(f32::total_cmp);
            let n = v.len();
            (v[(n - 1) / 2] + v[n / 2]) / 2.
        };
        Some((middle(|p| p.0) / w as f32, middle(|p| p.1) / h as f32))
    }
}
#[test]
fn measures_a_moving_scene() {
    let (w, h) = (2304usize, 1296usize);
    // Random smooth spots, and a person-sized part that moves on its own.
    let spot = |x: i32, y: i32| {
        let v = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)) as u32;
        ((v ^ (v >> 13)).wrapping_mul(1274126177) >> 24) as f32
    };
    let scene = |x: f32, y: f32| {
        let (x, y) = (x / 70. + 50., y / 70. + 50.);
        let (i, j, a, b) = (x as i32, y as i32, x.fract(), y.fract());
        let top = spot(i, j) * (1. - a) + spot(i + 1, j) * a;
        let low = spot(i, j + 1) * (1. - a) + spot(i + 1, j + 1) * a;
        (top * (1. - b) + low * b) as u8
    };
    let make = |dx: f32, dy: f32, person: f32| {
        let mut v = vec![128; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                let inside = (900..1300).contains(&x) && y > 400;
                let m = if inside { person } else { dx };
                v[y * w + x] = scene(x as f32 - m, y as f32 - dy);
            }
        }
        Small::new(&video::Pic::new(w, h, v))
    };
    let a = make(0., 0., 0.);
    for (dx, dy) in [(0., 0.), (37., 0.), (-52., 21.), (5., -3.)] {
        let begin = Instant::now();
        let s = a.shift(&make(dx, dy, dx + 40.), (0., 0.)).unwrap();
        let err = (s.0 * w as f32 - dx).abs().max((s.1 * h as f32 - dy).abs());
        eprintln!("kayma {dx} {dy}: hata {err:.2} piksel, {:?}", begin.elapsed());
        assert!(err < 1.5, "{s:?}");
    }
}
/// Shifts a real photo (PGM, 1280 x 720) with motion blur, noise and a separate person.
#[test]
#[ignore = "Needs a photo"]
fn measures_a_photo() {
    let raw = std::fs::read(std::env::var("KADRAJ_FOTO").unwrap()).unwrap();
    let photo = &raw[raw.len() - W * H..];
    let get = |x: f32, y: f32| {
        let (x, y) = (x.clamp(0., W as f32 - 2.), y.clamp(0., H as f32 - 2.));
        let (i, j) = (x as usize, y as usize);
        let (a, b) = (x.fract(), y.fract());
        let p = |i: usize, j: usize| photo[j * W + i] as f32;
        (p(i, j) * (1. - a) + p(i + 1, j) * a) * (1. - b)
            + (p(i, j + 1) * (1. - a) + p(i + 1, j + 1) * a) * b
    };
    // `gain` darkens the picture, as in a room without light.
    let make = |at: Point, blur: Point, gain: f32, seed: u32| {
        let mut v = vec![128; SIZE];
        let mut r = seed;
        for y in 0..H {
            for x in 0..W {
                let person = (500..720).contains(&x) && y > 250;
                let (sx, sy) = if person { (at.0 * 0.3, 0.) } else { at };
                let mut sum = 0.;
                for k in 0..4 {
                    let q = k as f32 / 4.;
                    sum += get(x as f32 - sx - blur.0 * q, y as f32 - sy - blur.1 * q);
                }
                r = r.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (r >> 24) as f32 / 255. * 10. - 5.;
                v[y * W + x] = (16. + (sum / 4. - 16.) * gain + noise).clamp(0., 255.) as u8;
            }
        }
        Small::new(&video::Pic::new(W, H, v))
    };
    for gain in [1., 0.3, 0.12] {
        let (mut worst, mut none) = (0f32, 0);
        let mut guess = (0., 0.);
        let mut prev = make((0., 0.), (0., 0.), gain, 1);
        let mut at = (0., 0.);
        let begin = Instant::now();
        let mut spent = Duration::ZERO;
        for n in 1..22 {
            // Soft start, 36 pixels per picture as at full motor speed, then a tilt.
            let step = if n < 14 { (36f32.min(n as f32 * 12.), 0.) } else { (0., -22.) };
            at = (at.0 + step.0, at.1 + step.1);
            let next = make(at, (step.0 * 0.4, step.1 * 0.4), gain, n * 77);
            let t = Instant::now();
            let s = prev.shift(&next, guess);
            spent += t.elapsed();
            match s {
                Some(s) => {
                    guess = s;
                    worst = worst.max((s.0 * W as f32 - step.0).abs());
                    worst = worst.max((s.1 * H as f32 - step.1).abs());
                }
                None => none += 1,
            }
            prev = next;
        }
        eprintln!("isik {gain}: en kotu hata {worst:.1} piksel (1280), olculemeyen {none}/21, {:?} kare basina, toplam {:?}", spent / 21, begin.elapsed());
    }
}
