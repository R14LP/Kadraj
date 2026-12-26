#![windows_subsystem = "windows"]
mod account;
mod keys;
mod leave;
mod logo;
mod media;
mod motion;
mod studio;
fn icon() -> egui::IconData {
    egui::IconData {
        width: 256,
        height: 256,
        rgba: include_bytes!(concat!(env!("OUT_DIR"), "/lens.rgba")).to_vec(),
    }
}
mod obs;
mod onboard;
mod preview;
mod ptz;
mod stamp;
mod tapo;
mod track;
mod tray;
mod video;
use eframe::egui;
use std::{
    collections::VecDeque,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
const W: usize = 1280;
const H: usize = 720;
const SIZE: usize = W * H * 3 / 2;
type Shared = Arc<Mutex<State>>;
type Point = (f32, f32);
fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}
/// Read-only bundled asset next to `Kadraj.exe` (DLLs, ONNX models, bundled FFmpeg).
fn asset(n: &str) -> PathBuf {
    let p = std::env::current_exe().unwrap().with_file_name(n);
    if cfg!(test) && !p.exists() {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(n)
    } else {
        p
    }
}
/// Writable user data path (`ayarlar.json`, `hesap.dat`, logs, `Medya`).
/// Portable next to `Kadraj.exe` in normal folders; automatically switches to
/// `%LOCALAPPDATA%\Kadraj` when installed inside a read-only folder (MSIX / Program Files).
fn file(n: &str) -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let low = exe_dir.to_string_lossy().to_ascii_lowercase();
        let readonly_install = low.contains("\\windowsapps\\")
            || low.contains("\\program files\\")
            || low.contains("\\program files (x86)\\");
        if !cfg!(test) && readonly_install {
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let d = PathBuf::from(local).join("Kadraj");
                let _ = std::fs::create_dir_all(&d);
                return d;
            }
        }
        exe_dir
    });
    let p = dir.join(n);
    if cfg!(test) && !p.exists() {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(n)
    } else {
        p
    }
}
/// Adds a line with the time to a log file. A full file is kept once as "-eski".
fn log(name: &str, limit: u64, line: &str) {
    use std::io::Write;
    let path = file(&format!("{name}.txt"));
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > limit) {
        let _ = std::fs::rename(&path, file(&format!("{name}-eski.txt")));
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path);
    if let Ok(mut f) = f {
        let _ = writeln!(f, "{} {line}", chrono::Local::now().format("%H:%M:%S%.3f"));
    }
}
#[derive(Clone)]
struct Camera {
    ip: Ipv4Addr,
    user: String,
    pass: String,
    stream: u8,
    demo: bool,
}
struct State {
    desk: studio::Desk,
    run: bool,
    frame: Option<video::Pic>,
    raw: Option<video::Pic>,
    last: Instant,
    lost: bool,
    fps: u32,
    zoom: f32,
    current_zoom: f32,
    speed: f32,
    pan: Point,
    center: Point,
    target: Option<Point>,
    mode: u8,
    motor: bool,
    command: Option<Point>,
    /// The arrow that is held down and when that was last seen.
    hold: Option<(Point, Instant)>,
    /// Set when the camera reports its angle.
    precise: bool,
    /// Recent camera angles and where tracking wants to look.
    pose: VecDeque<(Instant, Point)>,
    aim: Option<follow::Aim>,
    /// The last detection and the arrival time of its picture.
    sight: Option<(Instant, Point)>,
    /// The angle to which tracking turns now.
    goal: Option<Point>,
    cast: bool,
    obs_error: bool,
    ai_error: bool,
    message: String,
    ptz: String,
}
impl Default for State {
    fn default() -> Self {
        Self {
            desk: studio::Desk::default(),
            run: false,
            frame: None,
            raw: None,
            last: Instant::now(),
            lost: false,
            fps: 0,
            zoom: 1.,
            current_zoom: 1.,
            speed: 1.,
            pan: (0.5, 0.5),
            center: (0.5, 0.5),
            target: None,
            mode: 0,
            motor: false,
            command: None,
            hold: None,
            precise: false,
            pose: VecDeque::new(),
            aim: None,
            sight: None,
            goal: None,
            cast: false,
            obs_error: false,
            ai_error: false,
            message: String::new(),
            ptz: "ONVIF bekleniyor".into(),
        }
    }
}
mod follow;
mod ui;
fn main() -> eframe::Result<()> {
    if tray::second() {
        return Ok(());
    }
    eframe::run_native(
        "Kadraj  •  Tapo C211",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_icon(icon())
                .with_inner_size([1140., 808.])
                .with_min_inner_size([960., 680.]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(ui::App::with_gl(cc)))),
    )
}
mod driver;
#[cfg(test)]
mod tests;
