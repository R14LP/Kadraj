//! Removes the "tapo" mark that the camera writes into the picture. Only its own pixels are
//! filled from their surroundings, so the rest of the corner keeps its detail.
/// One bit per pixel at 2304 x 1296, for the area that starts at `TOP` on the left border.
const BITS: &[u8] = include_bytes!("tapo-yazisi.bin");
const SIZE: (usize, usize) = (264, 112);
const TOP: usize = 1165;
const FULL: usize = 2304;
/// One covered pixel with its four free neighbors as (index, weight).
struct Spot {
    at: usize,
    from: [(usize, f32); 4],
}
pub struct Logo {
    size: (usize, usize),
    luma: Vec<Spot>,
    chroma: Vec<Spot>,
}
fn spots(w: usize, h: usize, covered: &dyn Fn(usize, usize) -> bool) -> Vec<Spot> {
    let (x1, y0) = (w * 13 / 100, h * 88 / 100);
    let mut out = Vec::new();
    for y in y0..h {
        for x in 0..x1 {
            if !covered(x, y) {
                continue;
            }
            let find = |dx: i32, dy: i32| {
                (1..200).find_map(|n| {
                    let (u, v) = (x as i32 + dx * n, y as i32 + dy * n);
                    if u < 0 || v < 0 || u >= w as i32 || v >= h as i32 {
                        return Some((0, 0.));
                    }
                    let (u, v) = (u as usize, v as usize);
                    (!covered(u, v)).then(|| (v * w + u, 1. / n as f32))
                })
            };
            let mut from = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .map(|(dx, dy)| find(dx, dy).unwrap_or((0, 0.)));
            let sum: f32 = from.iter().map(|f| f.1).sum();
            from.iter_mut().for_each(|f| f.1 /= sum.max(1e-6));
            out.push(Spot { at: y * w + x, from });
        }
    }
    out
}
impl Logo {
    pub fn new(w: usize, h: usize) -> Self {
        let bit = |x: i32, y: i32| {
            let y = y - TOP as i32;
            let inside = x >= 0 && y >= 0 && x < SIZE.0 as i32 && y < SIZE.1 as i32;
            inside && {
                let i = y as usize * SIZE.0.div_ceil(8) + x as usize / 8;
                BITS[i] & (128 >> (x % 8)) != 0
            }
        };
        let k = FULL as f32 / w as f32;
        // The mark has a dark outline and soft edges after compression.
        let covered = |x: f32, y: f32, reach: i32| {
            let (cx, cy) = ((x * k) as i32, (y * k) as i32);
            (-reach..=reach)
                .step_by(2)
                .any(|dy| (-reach..=reach).step_by(2).any(|dx| bit(cx + dx, cy + dy)))
        };
        let reach = if k > 1.2 { 6 } else { 4 };
        Self {
            size: (w, h),
            luma: spots(w, h, &|x, y| covered(x as f32 + 0.5, y as f32 + 0.5, reach)),
            chroma: spots(w / 2, h / 2, &|x, y| {
                covered(x as f32 * 2. + 1., y as f32 * 2. + 1., reach + 2)
            }),
        }
    }
    pub fn clean(&self, data: &mut [u8]) {
        let (y, uv) = data.split_at_mut(self.size.0 * self.size.1);
        for s in &self.luma {
            y[s.at] = s.from.iter().map(|f| y[f.0] as f32 * f.1).sum::<f32>().round() as u8;
        }
        for s in &self.chroma {
            for c in 0..2 {
                let v: f32 = s.from.iter().map(|f| uv[f.0 * 2 + c] as f32 * f.1).sum();
                uv[s.at * 2 + c] = v.round() as u8;
            }
        }
    }
}
#[test]
fn removes_only_the_mark() {
    for (w, h) in [(2304usize, 1296usize), (1280, 720)] {
        let mut v = vec![128u8; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                v[y * w + x] = 60 + (x * 40 / w) as u8 + (y * 40 / h) as u8;
            }
        }
        let clean = v.clone();
        let k = FULL as f32 / w as f32;
        let mut marked = 0;
        for y in 0..h {
            for x in 0..w / 8 {
                let (u, t) = ((x as f32 * k) as usize, (y as f32 * k) as usize);
                if u < SIZE.0 && (TOP..TOP + SIZE.1).contains(&t) {
                    let i = (t - TOP) * SIZE.0 / 8 + u / 8;
                    if BITS[i] & (128 >> (u % 8)) != 0 {
                        v[y * w + x] = 235;
                        marked += 1;
                    }
                }
            }
        }
        assert!(marked > 1500);
        let begin = std::time::Instant::now();
        let logo = Logo::new(w, h);
        let built = begin.elapsed();
        let begin = std::time::Instant::now();
        logo.clean(&mut v);
        eprintln!("{w}: hazirlik {built:?}, kare {:?}", begin.elapsed());
        let worst = v.iter().zip(&clean).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 2, "{w}: {worst}");
    }
}
