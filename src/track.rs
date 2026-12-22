use super::*;
use anyhow::Result;
use ort::{session::Session, value::Tensor};
pub fn model(mode: u8) -> Result<Session> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = ort::init_from(file("onnxruntime.dll").to_string_lossy()).commit();
    });
    let cores = thread::available_parallelism().map_or(3, |n| (n.get() / 2).clamp(3, 6));
    Ok(Session::builder()?
        .with_intra_threads(cores)?
        .commit_from_file(file(if mode == 1 {
            "person.onnx"
        } else {
            "face.onnx"
        }))?)
}
pub fn detect(
    net: &mut Session,
    mode: u8,
    data: &crate::video::Pic,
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
            let px = data.pixel(x * data.w / w, y * data.h / rows);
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
    // A weaker match is enough where the person is expected.
    let limit = |x: f32, y: f32, normal: f32| {
        if prev.is_some_and(|p| (x - p.0).hypot(y - p.1) < 0.2) {
            normal * 0.65
        } else {
            normal
        }
    };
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
            let (x, y) = ((b[0] + b[2]) / 2., (b[1] + b[3]) / 2.);
            if s[1] > limit(x, y, 0.78) {
                add(x, y, s[1]);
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
                    if score < 0.3 {
                        continue;
                    }
                    let at = (
                        (p[0] + x as f32) * stride as f32 / 640.,
                        (p[1] + y as f32) * stride as f32 / 360.,
                    );
                    // People on screens and posters are small. A new target must be taller.
                    let near = limit(at.0, at.1, 0.48);
                    let tall = p[3].exp() * stride as f32 / 360.;
                    if score > near && tall > if near < 0.48 { 0.12 } else { 0.2 } {
                        add(at.0, at.1, score);
                    }
                }
            }
        }
    }
    Ok(best)
}
/// Adds a line to takip-izle.txt if that file exists next to the app. It holds only numbers.
fn trace(on: bool, line: impl FnOnce() -> String) {
    use std::io::Write;
    if on {
        if std::fs::metadata(file("takip-izle.txt")).is_ok_and(|m| m.len() > 2_000_000) {
            return;
        }
        let f = std::fs::OpenOptions::new()
            .append(true)
            .open(file("takip-izle.txt"));
        if let Ok(mut f) = f {
            let _ = writeln!(
                f,
                "{} {}",
                chrono::Local::now().format("%H:%M:%S%.3f"),
                line()
            );
        }
    }
}
pub fn start(sh: Shared) {
    thread::spawn(move || {
        let log = !cfg!(test) && file("takip-izle.txt").exists();
        let mut active = 0;
        let mut net = None;
        let mut last = Instant::now();
        let mut follow = follow::Follow::default();
        let mut was = false;
        let mut round = Instant::now();
        loop {
            let cadence = sh.lock().unwrap().desk.lib.cadence.clamp(90, 500);
            // The interval counts from start to start, so detection time is not added to it.
            thread::sleep(ms(cadence).saturating_sub(round.elapsed()).max(ms(10)));
            round = Instant::now();
            let (mode, raw, prev, angle) = {
                let s = sh.lock().unwrap();
                if !s.run {
                    return;
                }
                if s.desk.privacy
                    || s.desk.frozen.is_some()
                    || s.mode == 0
                    || s.last.elapsed() > ms(500)
                {
                    was = false;
                    continue;
                }
                let on = s.following();
                if !on || !was || active != s.mode {
                    follow = Default::default();
                }
                was = on;
                let flip = (s.desk.lib.flip_x, s.desk.lib.flip_y);
                let shot = s.last - follow::VIDEO_LAG;
                let angle = if on {
                    follow::pose_at(&s.pose, shot).map(|p| (shot, p, flip))
                } else {
                    None
                };
                let prev = match angle {
                    Some((t, p, flip)) => follow.expect(t, p, flip),
                    None => s.target,
                };
                (s.mode, s.raw.clone(), prev, angle)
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
            if s.following() {
                if let (Some(at), Some((t, pose, flip))) = (point, angle) {
                    follow.saw(t, at, pose, flip);
                }
                if let Some(&(_, pose)) = s.pose.back() {
                    let limit = s.desk.lib.threshold.clamp(0.06, 0.35);
                    s.aim = follow.aim(Instant::now(), pose, limit);
                    let (aim, pace, late) =
                        (s.aim, s.pace, angle.map(|a| a.0.elapsed().as_millis()));
                    trace(log, || {
                        format!("goruldu={point:?} beklenen={prev:?} aci={pose:?} hedef={aim:?} motor={pace:?} gecikme={late:?} {follow:?}")
                    });
                }
                continue;
            }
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
