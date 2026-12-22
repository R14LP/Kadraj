#![windows_subsystem = "windows"]
mod keys;
mod media;
mod studio;
fn icon() -> egui::IconData {
    egui::IconData {
        width: 256,
        height: 256,
        rgba: include_bytes!(concat!(env!("OUT_DIR"), "/lens.rgba")).to_vec(),
    }
}
mod obs;
mod preview;
mod ptz;
mod track;
mod video;
use eframe::egui;
use std::{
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
fn file(n: &str) -> PathBuf {
    let p = std::env::current_exe().unwrap().with_file_name(n);
    if cfg!(test) && !p.exists() {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(n)
    } else {
        p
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
    frame: Option<Arc<Vec<u8>>>,
    raw: Option<Arc<Vec<u8>>>,
    last: Instant,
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
    cast: bool,
    obs_error: bool,
    ai_error: bool,
    message: String,
    ptz: &'static str,
}
impl Default for State {
    fn default() -> Self {
        Self {
            desk: studio::Desk::default(),
            run: false,
            frame: None,
            raw: None,
            last: Instant::now(),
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
            cast: false,
            obs_error: false,
            ai_error: false,
            message: String::new(),
            ptz: "ONVIF bekleniyor",
        }
    }
}
mod ui;
fn main() -> eframe::Result<()> {
    eframe::run_native(
        "Kadraj  •  Tapo C211",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_icon(icon())
                .with_inner_size([1140., 808.])
                .with_min_inner_size([850., 560.]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(ui::App::with_gl(cc)))),
    )
}
mod driver;
#[cfg(test)]
mod tests;
