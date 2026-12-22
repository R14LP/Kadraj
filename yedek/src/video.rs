use super::*;
use anyhow::{ensure, Result};
use futures::StreamExt;
use retina::{
    client::{Credentials, PlayOptions, Session, SessionOptions, SetupOptions},
    codec::{CodecItem, FrameFormat},
};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

async fn stream(c: &Camera, mut input: std::process::ChildStdin) -> Result<()> {
    let auth = Credentials {
        username: c.user.clone(),
        password: c.pass.clone(),
    };
    let url = url::Url::parse(&format!("rtsp://{}:554/stream{}", c.ip, c.stream))?;
    let mut s = Session::describe(url, SessionOptions::default().creds(Some(auth))).await?;
    let i = s
        .streams()
        .iter()
        .position(|s| s.encoding_name().eq_ignore_ascii_case("h264"))
        .ok_or(anyhow::anyhow!("H264"))?;
    s.setup(i, SetupOptions::default().frame_format(FrameFormat::SIMPLE))
        .await?;
    let frames = s.play(PlayOptions::default()).await?.demuxed()?;
    tokio::pin!(frames);
    while let Some(v) = frames.next().await {
        if let CodecItem::VideoFrame(f) = v? {
            input.write_all(f.data())?;
        }
    }
    Ok(())
}
pub fn start(c: Camera, shared: Shared, ctx: egui::Context) {
    thread::spawn(move || {
        let result = run(&c, &shared, ctx);
        let mut s = shared.lock().unwrap();
        if s.run {
            s.message = match result {
                Ok(_) => "Akış sona erdi.".into(),
                Err(e) => e.to_string(),
            };
        }
        s.run = false;
        s.frame = None;
        s.cast = false;
    });
}
fn run(c: &Camera, shared: &Shared, ctx: egui::Context) -> Result<()> {
    let local = file("ffmpeg.exe");
    let mut cmd = Command::new(if local.exists() {
        local
    } else {
        "ffmpeg.exe".into()
    });
    cmd.creation_flags(0x08000000)
        .args(["-nostdin", "-loglevel", "error", "-filter_threads", "1"]);
    if c.demo {
        cmd.args(["-re", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=20"]);
    } else {
        cmd.args([
            "-threads",
            "1",
            "-flags",
            "low_delay",
            "-probesize",
            "32",
            "-analyzeduration",
            "1",
            "-f",
            "h264",
            "-i",
            "pipe:0",
        ]);
    }
    let mut child = cmd
        .args([
            "-an",
            "-vf",
            "scale=1280:720:flags=fast_bilinear:out_color_matrix=bt601:out_range=tv",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "nv12",
            "-f",
            "rawvideo",
            "-threads",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            anyhow::anyhow!("FFmpeg bulunamadı. ffmpeg.exe dosyasını uygulamanın yanına koy.")
        })?;
    let input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let sh = shared.clone();
    let (signal, frames) = std::sync::mpsc::sync_channel(1);
    let render_sh = shared.clone();
    let renderer = thread::spawn(move || render(render_sh, ctx, frames));
    let reader = thread::spawn(move || {
        let mut time = Instant::now();
        let mut count = 0;
        loop {
            let mut data = vec![0; SIZE];
            if output.read_exact(&mut data).is_err() {
                break;
            }
            let mut s = sh.lock().unwrap();
            if !s.run {
                break;
            }
            count += 1;
            if time.elapsed().as_secs_f32() >= 1. {
                s.fps = (count as f32 / time.elapsed().as_secs_f32()).round() as u32;
                count = 0;
                time = Instant::now();
            }
            s.last = Instant::now();
            s.message.clear();
            s.raw = Some(Arc::new(data));
            let _ = signal.try_send(());
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let res=rt.block_on(async{
 let watch=async{loop{
 tokio::time::sleep(ms(70)).await;
 let s=shared.lock().unwrap();
 if !s.run{return Ok(());}
 ensure!(!reader.is_finished(),"Görüntü çözülemedi. FFmpeg ve H.264 akışını kontrol et.");
 ensure!(s.last.elapsed()<ms(if s.frame.is_some(){3500}else{12000}),"Görüntü zaman aşımı. IP ve Wi-Fi bağlantısını kontrol et.");
 }};
 if c.demo{return watch.await;}
 tokio::select!{r=watch=>r,r=stream(c,input)=>r.map_err(|e|if e.to_string().contains("401"){anyhow::anyhow!("Kamera hesabı reddedildi.")}else{anyhow::anyhow!("RTSP bağlantısı kesildi. IP, hesap ve 554 portunu kontrol et.")})}
 });
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    let _ = renderer.join();
    res
}

#[derive(Default)]
struct Lens {
    log: f32,
    velocity: f32,
}
impl Lens {
    // Critical damping in log space keeps the perceived rate similar at all magnifications.
    fn step(&mut self, goal: f32, dt: f32) -> f32 {
        let g = goal.clamp(1., 10.).ln();
        let d = self.log - g;
        let rate = 8.5;
        let q = self.velocity + rate * d;
        let decay = (-rate * dt).exp();
        self.log = g + (d + q * dt) * decay;
        self.velocity = (self.velocity - rate * q * dt) * decay;
        if (self.log - g).abs() < 0.001 && self.velocity.abs() < 0.012 {
            self.log = g;
            self.velocity = 0.;
            return goal;
        }
        self.log.exp().clamp(1., 10.)
    }
}
pub fn bounds(p: Point, z: f32) -> Point {
    let h = 0.5 / z.clamp(1., 10.);
    (p.0.clamp(h, 1. - h), p.1.clamp(h, 1. - h))
}
pub fn drag(s: &mut State, delta: Point) {
    let z = s.current_zoom;
    if z <= 1. {
        return;
    }
    if s.desk.privacy {
        return;
    }
    if s.mode != 0 || s.desk.ease {
        s.pan = s.center;
    }
    s.manual();
    let delta = (
        if s.desk.lib.look.mirror {
            -delta.0
        } else {
            delta.0
        },
        if s.desk.lib.look.invert {
            -delta.1
        } else {
            delta.1
        },
    );
    if s.mode != 0 {
        s.pan = s.center;
        s.mode = 0;
        s.target = None;
        s.command = None;
    }
    s.pan = bounds((s.pan.0 - delta.0 / z, s.pan.1 - delta.1 / z), z);
}
fn render(shared: Shared, ctx: egui::Context, frames: std::sync::mpsc::Receiver<()>) {
    use std::sync::mpsc::RecvTimeoutError::*;
    let mut camera = None;
    let mut lens = Lens::default();
    let mut center = (0.5f32, 0.5f32);
    let mut tick = Instant::now();
    let mut previous = None;
    let mut cropped = vec![0; SIZE];
    let mut blank = vec![16; SIZE];
    blank[W * H..].fill(128);
    let blank = Arc::new(blank);
    let mut prev_look = studio::Look::default();
    let mut processed = None;
    let mut prev_record = false;
    let mut prev_preview = false;
    let mut sent = Instant::now();
    loop {
        if matches!(frames.recv_timeout(ms(16)), Err(Disconnected)) {
            break;
        }
        let (
            data,
            goal,
            speed,
            target,
            cast,
            old_zoom,
            tracking,
            look,
            snap,
            photo,
            record,
            hide,
            private,
        ) = {
            let mut s = shared.lock().unwrap();
            if !s.run {
                break;
            }
            let Some(data) = s.raw.clone() else { continue };
            if s.desk
                .tour
                .is_some_and(|t| t.elapsed() >= ms(s.desk.lib.interval.clamp(3, 120) * 1000))
            {
                s.next_shot();
            }
            let private = s.desk.privacy;
            let data = if private {
                blank.clone()
            } else {
                s.desk.frozen.clone().unwrap_or(data)
            };
            let photo = !private && s.desk.photo.is_some_and(|t| t <= Instant::now());
            if photo {
                s.desk.photo = None;
            }
            let snap = std::mem::take(&mut s.desk.snap);
            (
                data,
                s.zoom,
                s.speed,
                if s.mode != 0 {
                    s.target.unwrap_or((0.5, 0.5))
                } else {
                    s.pan
                },
                s.cast,
                s.current_zoom,
                s.mode != 0 || s.desk.ease,
                if private {
                    studio::Look::default()
                } else {
                    s.desk.lib.look
                },
                snap,
                photo,
                s.desk.record,
                s.desk.preview_off,
                private,
            )
        };
        let dt = tick.elapsed().as_secs_f32().min(0.08);
        tick = Instant::now();
        let zoom = if snap {
            lens.log = goal.ln();
            lens.velocity = 0.;
            goal
        } else {
            lens.step(goal, dt * speed)
        };
        let old = center;
        let follow = |x: f32, d: f32| {
            if snap || !tracking || (x - d).abs() < 0.0001 {
                d
            } else {
                x + (d - x) * (1. - (-6. * dt * speed).exp())
            }
        };
        let dest = bounds(target, zoom);
        center = bounds((follow(center.0, dest.0), follow(center.1, dest.1)), zoom);
        let changed = previous.as_ref().is_none_or(|p| !Arc::ptr_eq(p, &data)) || look != prev_look;
        if !changed
            && zoom == old_zoom
            && center == old
            && cast == camera.is_some()
            && !photo
            && prev_record == record
            && prev_preview == hide
            && (!cast || sent.elapsed() < ms(48))
        {
            continue;
        }
        if changed {
            processed = Some(look.process(&data));
            previous = Some(data);
            prev_look = look;
        }
        let frame = processed.as_ref().unwrap().clone();
        let view = look.map(center);
        let mut output = None;
        if !cast {
            camera = None;
        }
        if cast || photo || record {
            if zoom > 1. {
                crop(&frame, &mut cropped, zoom, view);
            }
            let bytes = if zoom > 1. { &cropped } else { frame.as_ref() };
            if cast {
                if camera.is_none() {
                    camera = obs::CameraOut::open();
                }
                if let Some(out) = camera.as_mut() {
                    out.write(bytes);
                    sent = Instant::now();
                } else {
                    let mut s = shared.lock().unwrap();
                    s.cast = false;
                    s.obs_error = true;
                }
            }
            if photo || record {
                output = Some(if zoom > 1. {
                    Arc::new(cropped.clone())
                } else {
                    frame.clone()
                });
            }
        }
        let mut s = shared.lock().unwrap();
        if !s.run {
            break;
        }
        if private != s.desk.privacy {
            continue;
        }
        if photo && !s.desk.privacy {
            media::photo(shared.clone(), output.clone().unwrap());
        }
        let launch = record && s.desk.record && s.desk.started.is_none() && !s.desk.finalizing;
        if record {
            s.desk.output = output;
        }
        if launch {
            s.desk.started = Some(Instant::now());
        }
        s.current_zoom = zoom;
        s.center = center;
        s.frame = Some(frame);
        s.desk.display_center = view;
        if center == dest && zoom == goal {
            s.desk.ease = false;
        }
        if zoom == 1. && s.zoom == 1. {
            s.pan = (0.5, 0.5);
        }
        drop(s);
        if launch {
            media::record(shared.clone());
        }
        if !hide || hide != prev_preview || prev_record != record || photo {
            ctx.request_repaint();
        }
        prev_record = record;
        prev_preview = hide;
    }
}
// BT.601 limited-range NV12. The detector samples only its own input pixels.
pub fn pixel(data: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = W * H + (y / 2) * W + (x & !1);
    let l = (data[y * W + x] as i32 - 16) * 298 + 128;
    let u = data[i] as i32 - 128;
    let v = data[i + 1] as i32 - 128;
    [l + 409 * v, l - 100 * u - 208 * v, l + 516 * u].map(|c| (c >> 8).clamp(0, 255) as u8)
}
pub fn crop(input: &[u8], out: &mut [u8], zoom: f32, center: Point) {
    let (src_y, src_uv) = input.split_at(W * H);
    let (dst_y, dst_uv) = out.split_at_mut(W * H);
    scale::<1>(src_y, dst_y, zoom, center);
    scale::<2>(src_uv, dst_uv, zoom, center);
}
// Cache the horizontally interpolated scanlines so high zoom reuses most work.
// Each UV pair is one sample; mixing adjacent U and V would corrupt colors.
fn scale<const C: usize>(src: &[u8], dst: &mut [u8], zoom: f32, center: Point) {
    let axis = |i: usize, n: usize, c: f32| {
        let span = n as f32 / zoom;
        let p = ((c * n as f32 - span * 0.5).clamp(0., n as f32 - span) + i as f32 / zoom)
            .min((n - 1) as f32);
        let k = (p as usize).min(n - 2);
        (k, ((p - k as f32) * 256.) as u16)
    };
    let mut xs = [(0usize, 0u16); W];
    for (x, slot) in xs[..W / C].iter_mut().enumerate() {
        *slot = axis(x, W / C, center.0);
    }
    let mut cache = [[0u8; W]; 2];
    let mut ids = [usize::MAX; 2];
    for (y, row) in dst.chunks_exact_mut(W).enumerate() {
        let (sy, b) = axis(y, H / C, center.1);
        for j in [sy, sy + 1] {
            if ids[j % 2] == j {
                continue;
            }
            ids[j % 2] = j;
            let source = &src[j * W..(j + 1) * W];
            let line = &mut cache[j % 2];
            for (x, &(k, a)) in xs[..W / C].iter().enumerate() {
                for ch in 0..C {
                    let i = k * C + ch;
                    line[x * C + ch] =
                        ((source[i] as u16 * (256 - a) + source[i + C] as u16 * a + 128) >> 8)
                            as u8;
                }
            }
        }
        let top = &cache[sy % 2];
        let bottom = &cache[1 - sy % 2];
        for i in 0..W {
            row[i] = ((top[i] as u16 * (256 - b) + bottom[i] as u16 * b + 128) >> 8) as u8;
        }
    }
}
#[cfg(test)]
mod lens_test {
    use super::*;
    #[test]
    fn presets_are_smooth() {
        let mut lens = Lens::default();
        let mut z = 1f32;
        for goal in [10., 1., 2., 5., 10., 2., 1.] {
            let up = goal > z;
            for _ in 0..90 {
                let next = lens.step(goal, 1. / 60.);
                assert!((next / z).ln().abs() < 0.13);
                assert!(if up {
                    next >= z - 0.0001 && next <= goal + 0.0001
                } else {
                    next <= z + 0.0001 && next >= goal - 0.0001
                });
                z = next;
            }
            assert_eq!(z, goal);
        }
    }
    #[test]
    fn frame_independent() {
        let mut l = Lens::default();
        let mut r = Lens::default();
        for _ in 0..30 {
            l.step(10., 1. / 60.);
        }
        for _ in 0..10 {
            r.step(10., 1. / 20.);
        }
        assert!((l.log - r.log).abs() < 0.0001);
    }
    #[test]

    fn fractional_samples() {
        let mut data = vec![0; SIZE];
        let mut out = vec![0; SIZE];
        data[H / 4 * W + W / 4 + 1] = 200;
        crop(&data, &mut out, 2., (0.5, 0.5));
        assert_eq!(out[1], 100);
        data[W * H..]
            .chunks_exact_mut(2)
            .for_each(|p| p.copy_from_slice(&[23, 174]));
        crop(&data, &mut out, 10., (1., 1.));
        assert!(out[W * H..].chunks_exact(2).all(|p| p == [23, 174]));
    }
    #[test]
    fn pan_edges() {
        let mut s = State {
            current_zoom: 2.,
            ..Default::default()
        };
        drag(&mut s, (0.25, -0.25));
        assert_eq!(s.pan, (0.375, 0.625));
        drag(&mut s, (1., -1.));
        assert_eq!(s.pan, (0.25, 0.75));
        assert_eq!(bounds(s.pan, 1.), (0.5, 0.5));
        s.mode = 2;
        s.center = (0.6, 0.6);
        drag(&mut s, (0., 0.));
        assert_eq!(s.pan, s.center);
        assert_eq!(s.mode, 0);
    }
    #[test]
    fn speed_scaling() {
        let mut slow = Lens::default();
        let mut fast = Lens::default();
        for _ in 0..10 {
            slow.step(5., 0.016 * 0.25);
            fast.step(5., 0.016 * 3.);
        }
        assert!(fast.log > slow.log);
        for _ in 0..420 {
            slow.step(5., 0.016 * 0.25);
            fast.step(5., 0.016 * 3.);
        }
        assert_eq!(slow.log, fast.log);
    }
}
