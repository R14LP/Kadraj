use super::*;
use anyhow::Result;
use ort::{session::Session, value::TensorRef};
pub fn model(mode: u8) -> Result<Session> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = ort::init_from(asset("onnxruntime.dll").to_string_lossy()).commit();
    });
    // Both UltraFace (1.3 MB) and YOLOX-Nano (3.6 MB) run in ~5-12 ms on 2 threads,
    // keeping peak CPU very low while delivering ~12-15 Hz gimbal-smooth updates.
    Ok(Session::builder()?
        .with_intra_threads(2)?
        .with_inter_threads(1)?
        .with_parallel_execution(false)?
        .with_intra_op_spinning(false)?
        .with_inter_op_spinning(false)?
        .with_denormal_as_zero()?
        .commit_from_file(asset(if mode == 1 {
            "person.onnx"
        } else {
            "face.onnx"
        }))?)
}
#[cfg(test)]
pub fn detect(
    net: &mut Session,
    mode: u8,
    data: &crate::video::Pic,
    prev: Option<Point>,
) -> Result<Option<Point>> {
    let mut buf = Vec::new();
    detect_with_buf(net, mode, data, prev, &mut buf)
}
/// Reads the square input dimension of a YOLOX model (416 for YOLOX-Nano, 640 for YOLOX-S).
fn person_dim(net: &Session) -> usize {
    net.inputs
        .first()
        .and_then(|i| i.input_type.tensor_shape())
        .and_then(|s| s.get(2).copied())
        .filter(|&d| d == 416 || d == 640)
        .map_or(416, |d| d as usize)
}
fn detect_with_buf(
    net: &mut Session,
    mode: u8,
    data: &crate::video::Pic,
    prev: Option<Point>,
    buf: &mut Vec<f32>,
) -> Result<Option<Point>> {
    let face = mode == 2;
    let (w, h, rows) = if face {
        (320, 240, 240)
    } else {
        let d = person_dim(net);
        (d, d, d * 9 / 16)
    };
    let need = 3 * w * h;
    if buf.len() != need {
        buf.resize(need, 114f32);
    } else if !face {
        // Only the lower padding rows stay at 114; rows 0..rows are overwritten every frame.
        for c in 0..3 {
            buf[c * w * h + rows * w..(c + 1) * w * h].fill(114f32);
        }
    }
    let plane = w * h;
    let (dw, dh) = (data.w, data.h);
    for y in 0..rows {
        let sy = y * dh / rows;
        let row_off = y * w;
        for x in 0..w {
            let px = data.pixel(x * dw / w, sy);
            if face {
                buf[row_off + x] = (px[0] as f32 - 127.) * (1. / 128.);
                buf[plane + row_off + x] = (px[1] as f32 - 127.) * (1. / 128.);
                buf[2 * plane + row_off + x] = (px[2] as f32 - 127.) * (1. / 128.);
            } else {
                buf[row_off + x] = px[2] as f32;
                buf[plane + row_off + x] = px[1] as f32;
                buf[2 * plane + row_off + x] = px[0] as f32;
            }
        }
    }
    let out = net.run(ort::inputs![TensorRef::from_array_view(([1usize, 3, h, w], buf.as_slice()))?])?;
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
        let (wf, rf) = (w as f32, rows as f32);
        for stride in [8usize, 16, 32] {
            for y in 0..h / stride {
                for x in 0..w / stride {
                    let Some(p) = cells.next() else { break };
                    let score = p[4] * p[5];
                    if score < 0.25 {
                        continue;
                    }
                    let at = (
                        (p[0] + x as f32) * stride as f32 / wf,
                        (p[1] + y as f32) * stride as f32 / rf,
                    );
                    // People on screens and posters are small. A new target must be taller.
                    let near = limit(at.0, at.1, 0.42);
                    let tall = p[3].exp() * stride as f32 / rf;
                    if score > near && tall > if near < 0.42 { 0.12 } else { 0.2 } {
                        add(at.0, at.1, score);
                    }
                }
            }
        }
    }
    Ok(best)
}
pub fn start(sh: Shared) {
    thread::spawn(move || {
        // Only numbers are written, and only if the file exists next to the app.
        let trace = !cfg!(test) && file("takip-kayit.txt").exists();
        let mut active = 0;
        let mut net = None;
        let mut last = Instant::now();
        let mut follow = follow::Follow::default();
        let mut was = false;
        let mut round = Instant::now();
        let mut buf: Vec<f32> = Vec::new();
        let mut last_pic: Option<video::Pic> = None;
        let mut last_det: Option<Point> = None;
        let mut calm: u32 = 0;
        loop {
            let (base, fast, motor_busy) = {
                let s = sh.lock().unwrap();
                let c = s.desk.lib.cadence.clamp(60, 500);
                let busy = s.aim.is_some_and(|a| a.active != [false; 2]) || s.command.is_some();
                (if s.desk.lib.fast { 60 } else { c }, s.desk.lib.fast, busy)
            };
            // While the subject sits still and the motor rests, relax cadence gently to save CPU.
            // Any motion or motor turn snaps immediately back to full gimbal update rate (~12-15 Hz).
            let cadence = if fast || motor_busy || calm < 10 {
                base
            } else {
                (base * 2).clamp(180, 260)
            };
            let floor = if fast { 12 } else { 20 };
            thread::sleep(ms(cadence).saturating_sub(round.elapsed()).max(ms(floor)));
            round = Instant::now();
            let (mode, raw, prev, angle, came) = {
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
                    calm = 0;
                    last_pic = None;
                    continue;
                }
                let on = s.following();
                if !on || !was || active != s.mode {
                    follow = Default::default();
                    calm = 0;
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
                (s.mode, s.raw.clone(), prev, angle, s.last)
            };
            let Some(rgb) = raw else { continue };
            if last_pic.as_ref().is_some_and(|p| p.same(&rgb)) && active == mode {
                continue;
            }
            last_pic = Some(rgb.clone());
            if active != mode {
                net = std::panic::catch_unwind(|| model(mode))
                    .ok()
                    .and_then(Result::ok);
                active = mode;
                calm = 0;
                last_det = None;
            }
            let result = net
                .as_mut()
                .and_then(|n| detect_with_buf(n, mode, &rgb, prev, &mut buf).ok());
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
            let moved = match (point, last_det) {
                (Some(a), Some(b)) => (a.0 - b.0).hypot(a.1 - b.1) > 0.015,
                _ => true,
            };
            last_det = point;
            if moved || point.is_none() {
                calm = 0;
            } else {
                calm = calm.saturating_add(1);
            }
            s.target = point;
            if point.is_some() {
                s.desk.used = Some(Instant::now());
                s.sight = point.map(|p| (came, p));
            }
            if s.following() {
                if let (Some(at), Some((t, pose, flip))) = (point, angle) {
                    follow.saw(t, at, pose, flip);
                }
                if let Some(&(_, pose)) = s.pose.back() {
                    let limit = s.desk.lib.threshold.clamp(0.06, 0.35);
                    let limit = if s.desk.lib.fast { limit.min(0.12) } else { limit };
                    let rest = s.rest();
                    s.aim = follow.aim(Instant::now(), pose, limit, rest);
                    let (aim, goal, late) =
                        (s.aim, s.goal, angle.map(|a| a.0.elapsed().as_millis()));
                    drop(s);
                    if trace {
                        log("takip-kayit", 2_000_000, &format!("goruldu={point:?} beklenen={prev:?} aci={pose:?} hedef={aim:?} motor={goal:?} gecikme={late:?} {follow:?}"));
                    }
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
