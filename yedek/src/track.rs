use super::*;
use anyhow::Result;
use ort::{session::Session, value::Tensor};
pub fn model(mode: u8) -> Result<Session> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = ort::init_from(file("onnxruntime.dll").to_string_lossy()).commit();
    });
    Ok(Session::builder()?
        .with_intra_threads(3)?
        .commit_from_file(file(if mode == 1 {
            "person.onnx"
        } else {
            "face.onnx"
        }))?)
}
pub fn detect(
    net: &mut Session,
    mode: u8,
    data: &[u8],
    prev: Option<Point>,
) -> Result<Option<Point>> {
    let face = mode == 2;
    let (w, h, rows) = if face {
        (320, 240, 240)
    } else {
        (640, 640, 360)
    };
    let mut a = vec![114f32; 3 * w * h];
    for y in 0..rows {
        for x in 0..w {
            let px = crate::video::pixel(data, x * W / w, y * H / rows);
            for c in 0..3 {
                a[c * w * h + y * w + x] = if face {
                    (px[c] as f32 - 127.) / 128.
                } else {
                    px[2 - c] as f32
                };
            }
        }
    }
    let out = net.run(ort::inputs![Tensor::from_array(([1usize, 3, h, w], a))?])?;
    let mut best = None;
    let mut rank = f32::NEG_INFINITY;
    let mut add = |x: f32, y: f32, score: f32| {
        if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
            return;
        }
        let (px, py) = prev.unwrap_or((0.5, 0.5));
        let r = score - (x - px).hypot(y - py) * if prev.is_some() { 0.8 } else { 0.25 };
        if r > rank {
            best = Some((x, y));
            rank = r;
        }
    };
    if face {
        let scores = out["scores"].try_extract_tensor::<f32>()?.1;
        let boxes = out["boxes"].try_extract_tensor::<f32>()?.1;
        for (s, b) in scores.chunks_exact(2).zip(boxes.chunks_exact(4)) {
            if s[1] > 0.78 {
                add((b[0] + b[2]) / 2., (b[1] + b[3]) / 2., s[1]);
            }
        }
    } else {
        let v = out[0].try_extract_tensor::<f32>()?.1;
        let mut cells = v.chunks_exact(85);
        for stride in [8usize, 16, 32] {
            for y in 0..640 / stride {
                for x in 0..640 / stride {
                    let Some(p) = cells.next() else { break };
                    let score = p[4] * p[5];
                    if score > 0.48 {
                        add(
                            (p[0] + x as f32) * stride as f32 / 640.,
                            (p[1] + y as f32) * stride as f32 / 360.,
                            score,
                        );
                    }
                }
            }
        }
    }
    Ok(best)
}
pub fn start(sh: Shared) {
    thread::spawn(move || {
        let mut active = 0;
        let mut net = None;
        let mut last = Instant::now();
        loop {
            let cadence = sh.lock().unwrap().desk.lib.cadence.clamp(90, 500);
            thread::sleep(ms(cadence));
            let (mode, raw, prev) = {
                let s = sh.lock().unwrap();
                if !s.run {
                    return;
                }
                if s.desk.privacy
                    || s.desk.frozen.is_some()
                    || s.mode == 0
                    || s.last.elapsed() > ms(500)
                {
                    continue;
                }
                (s.mode, s.raw.clone(), s.target)
            };
            let Some(rgb) = raw else { continue };
            if active != mode {
                net = std::panic::catch_unwind(|| model(mode))
                    .ok()
                    .and_then(Result::ok);
                active = mode;
            }
            let result = net.as_mut().and_then(|n| detect(n, mode, &rgb, prev).ok());
            let mut s = sh.lock().unwrap();
            if !s.run || s.mode != mode || s.last.elapsed() > ms(500) {
                continue;
            }
            let Some(point) = result else {
                s.mode = 0;
                s.ai_error = true;
                s.target = None;
                active = 0;
                continue;
            };
            s.target = point;
            if let Some((x, y)) = point {
                if s.motor && last.elapsed() > ms(900) && s.command.is_none() {
                    let axis = |d: f32| {
                        if d.abs() > s.desk.lib.threshold.clamp(0.06, 0.35) {
                            d.signum() * 0.32
                        } else {
                            0.
                        }
                    };
                    let dir = (axis(x - 0.5), axis(0.5 - y));
                    if dir != (0., 0.) {
                        s.command = Some(dir);
                        last = Instant::now();
                    }
                }
            }
        }
    });
}
