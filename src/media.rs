use super::*;
use anyhow::{ensure, Result};
use std::{
    fs,
    io::Write,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
pub fn folder() -> PathBuf {
    if cfg!(test) {
        std::env::current_exe()
            .unwrap()
            .with_file_name("test-media")
    } else {
        file("Medya")
    }
}
fn target(ext: &str) -> Result<PathBuf> {
    let root = folder();
    fs::create_dir_all(&root)?;
    Ok(root.join(format!(
        "Kadraj-{}.{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"),
        ext
    )))
}
fn encoder() -> Command {
    let local = asset("ffmpeg.exe");
    let mut cmd = Command::new(if local.is_file() {
        local
    } else {
        "ffmpeg.exe".into()
    });
    cmd.creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "nv12",
            "-video_size",
            "1280x720",
            "-framerate",
            "20",
            "-i",
            "pipe:0",
            "-an",
            "-filter_threads",
            "1",
        ]);
    cmd
}
fn shoot(frame: &[u8]) -> Result<PathBuf> {
    let path = target("png")?;
    let mut child = encoder()
        .args(["-frames:v", "1", "-threads", "1"])
        .arg(&path)
        .spawn()?;
    let res = child.stdin.take().unwrap().write_all(frame);
    let end = child.wait()?;
    res?;
    ensure!(end.success());
    Ok(path)
}
pub fn photo(sh: Shared, frame: Arc<Vec<u8>>) {
    thread::spawn(move || {
        let msg = match shoot(&frame) {
            Ok(path) => format!(
                "Fotoğraf  ·  {}",
                path.file_name().unwrap().to_string_lossy()
            ),
            Err(_) => "Fotoğraf kaydedilemedi".into(),
        };
        sh.lock().unwrap().notify(msg);
    });
}
fn film(sh: &Shared) -> Result<PathBuf> {
    let path = target("mkv")?;
    // FFmpeg can need several seconds to start on a busy PC. Pictures wait in the queue for up
    // to ten seconds, so nothing is lost.
    let (queue, frames) = std::sync::mpsc::sync_channel::<Arc<Vec<u8>>>(200);
    let mut cmd = encoder();
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-crf",
        "19",
        "-threads",
        "2",
        "-g",
        "40",
        "-pix_fmt",
        "yuv420p",
    ])
    .arg(&path);
    let writer = thread::spawn(move || -> Result<()> {
        let mut child = cmd.spawn()?;
        let mut input = child.stdin.take().unwrap();
        let res = frames.into_iter().try_for_each(|f| input.write_all(&f));
        drop(input);
        let end = child.wait()?;
        res?;
        ensure!(end.success());
        Ok(())
    });
    let start = Instant::now();
    let mut tick = start;
    let mut count = 0;
    let mut blank = vec![16; SIZE];
    blank[W * H..].fill(128);
    let blank = Arc::new(blank);
    loop {
        let frame = {
            let mut s = sh.lock().unwrap();
            if !s.run || !s.desk.record {
                break;
            }
            s.desk.started = Some(start);
            if s.desk.privacy {
                blank.clone()
            } else {
                s.desk.output.clone().unwrap_or_else(|| blank.clone())
            }
        };
        if queue.send(frame).is_err() {
            break;
        }
        count += 1;
        tick += ms(50);
        if tick.elapsed() > ms(250) {
            tick = Instant::now();
        }
        thread::sleep(tick.saturating_duration_since(Instant::now()));
    }
    drop(queue);
    {
        let mut s = sh.lock().unwrap();
        s.desk.finalizing = true;
        s.desk.record = false;
    }
    writer.join().unwrap()?;
    if count == 0 {
        let _ = fs::remove_file(&path);
    }
    ensure!(count > 0);
    Ok(path)
}
pub fn record(sh: Shared) {
    thread::spawn(move || {
        let msg = match film(&sh) {
            Ok(p) => format!("Video  ·  {}", p.file_name().unwrap().to_string_lossy()),
            Err(_) => "Kayıt başarısız. FFmpeg ve disk alanını kontrol et.".into(),
        };
        let mut s = sh.lock().unwrap();
        s.desk.record = false;
        s.desk.finalizing = false;
        s.desk.started = None;
        s.desk.output = None;
        s.notify(msg);
    });
}
#[test]
fn local_recording() {
    let mut v = vec![128; SIZE];
    for (i, p) in v[..W * H].iter_mut().enumerate() {
        *p = (i * 7919 % 200) as u8 + 20;
    }
    let f = Arc::new(v);
    assert!(shoot(&f).unwrap().metadata().unwrap().len() > 100);
    // The first recording is shorter than the start of FFmpeg.
    for length in [150, 900] {
        let mut s = State {
            run: true,
            ..Default::default()
        };
        s.desk.output = Some(f.clone());
        s.desk.record = true;
        let sh = Arc::new(Mutex::new(s));
        let copy = sh.clone();
        let t = thread::spawn(move || film(&copy).unwrap());
        thread::sleep(ms(length));
        sh.lock().unwrap().desk.record = false;
        let path = t.join().unwrap();
        assert!(path.metadata().unwrap().len() > 20_000, "{length}");
    }
}
