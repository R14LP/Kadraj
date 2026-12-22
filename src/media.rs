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
    let local = file("ffmpeg.exe");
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
    let mut child = encoder()
        .args([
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
        .arg(&path)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let start = Instant::now();
    let mut tick = start;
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
        if input.write_all(&frame).is_err() {
            break;
        }
        tick += ms(50);
        if tick.elapsed() > ms(250) {
            tick = Instant::now();
        }
        thread::sleep(tick.saturating_duration_since(Instant::now()));
    }
    drop(input);
    {
        let mut s = sh.lock().unwrap();
        s.desk.finalizing = true;
        s.desk.record = false;
    }
    ensure!(child.wait()?.success());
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
#[ignore = "Uses FFmpeg and writes into the test directory"]
fn local_recording() {
    let mut v = vec![128; SIZE];
    v[..W * H].fill(140);
    let f = Arc::new(v);
    assert!(shoot(&f).unwrap().metadata().unwrap().len() > 100);
    let sh = Arc::new(Mutex::new(State {
        run: true,
        ..Default::default()
    }));
    {
        let mut s = sh.lock().unwrap();
        s.desk.output = Some(f);
        s.desk.record = true;
    }
    let copy = sh.clone();
    let t = thread::spawn(move || film(&copy).unwrap());
    thread::sleep(ms(900));
    sh.lock().unwrap().desk.record = false;
    assert!(t.join().unwrap().metadata().unwrap().len() > 1000);
}
