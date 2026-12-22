use super::*;
use egui::*;
use keys::*;
const GREEN: Color32 = Color32::from_rgb(145, 255, 65);
const BLACK: Color32 = Color32::from_rgb(7, 9, 8);
const SURFACE: Color32 = Color32::from_rgb(17, 20, 18);
const CTRL: Color32 = Color32::from_rgb(32, 37, 33);
const LINE: Color32 = Color32::from_rgb(46, 53, 47);
const SUB: Color32 = Color32::from_rgb(166, 177, 168);
const TEXT: Color32 = Color32::from_rgb(241, 246, 242);
const ALERT: Color32 = Color32::from_rgb(255, 151, 114);
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
struct Settings {
    ip: String,
    stream: u8,
    speed: f32,
    binds: [Bind; N],
    lib: studio::Library,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            ip: String::new(),
            stream: 1,
            speed: 1.,
            binds: defaults(),
            lib: Default::default(),
        }
    }
}
fn parse_settings(bytes: &[u8]) -> Settings {
    let mut value = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
    if let Some(b) = value.get_mut("binds").and_then(|v| v.as_array_mut()) {
        b.resize(N, serde_json::json!({"key":0,"mods":0}));
    }
    let mut cfg: Settings = serde_json::from_value(value).unwrap_or_default();
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) {
        if v.get("binds").is_none() {
            if let Some(old) = v["keys"].as_array() {
                for (b, k) in cfg.binds.iter_mut().take(7).zip(old) {
                    if let Some(n) = k.as_u64().filter(|&n| n < 256) {
                        b.key = n as u8;
                    }
                }
            }
        }
    }
    cfg
}
fn text(t: &str, n: f32, c: Color32) -> RichText {
    RichText::new(t).size(n).color(c)
}
fn caption(ui: &mut Ui, t: &str) {
    ui.label(text(t, 12., SUB).monospace());
}
fn heading(ui: &mut Ui, t: &str) {
    ui.label(text(t, 18., TEXT).strong());
}
fn btn(ui: &mut Ui, t: &str, w: f32, h: f32, on: bool) -> Response {
    let color = if on { BLACK } else { TEXT };
    let fill = if on { GREEN } else { CTRL };
    let (r, res) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hot = res.hovered() && ui.is_enabled();
    let p = ui.painter();
    p.rect_filled(
        r,
        8,
        if hot {
            if on {
                Color32::from_rgb(176, 255, 119)
            } else {
                Color32::from_rgb(51, 61, 51)
            }
        } else {
            fill
        },
    );
    if res.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(1f32, GREEN), StrokeKind::Inside);
    }
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        t,
        FontId::proportional(if t.len() > 26 { 13. } else { 15. }),
        color,
    );
    if hot {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    res
}
fn fill(ui: &mut Ui, t: &str, on: bool) -> bool {
    btn(ui, t, ui.available_width(), 42., on).clicked()
}
fn card(ui: &mut Ui, margin: i8, f: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1f32, LINE))
        .corner_radius(16)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            f(ui);
        });
}
fn status(ui: &mut Ui, t: &str, active: bool) {
    ui.horizontal(|ui| {
        let color = if active { GREEN } else { SUB };
        let (r, _) = ui.allocate_exact_size(vec2(10., 12.), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, color);
        ui.label(text(t, 13., color));
    });
}
fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool) {
    ui.label(text(label, 14., SUB));
    ui.add(
        TextEdit::singleline(value)
            .password(password)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(12, 10)),
    );
}
#[derive(Default)]
pub struct App {
    cfg: Settings,
    tab: usize,
    editing: bool,
    pinned: bool,
    large: bool,
    backup: Option<(usize, studio::Slot)>,
    dirty: Option<Instant>,
    keys: Arc<Mutex<Controls>>,
    user: String,
    pass: String,
    cloud: String,
    /// The text field that is still being typed.
    draft: String,
    reveal: bool,
    spot: String,
    /// The account in the encrypted file.
    saved: Option<account::Account>,
    shared: Shared,
    demo: bool,
    show_keys: bool,
    help: bool,
    gpu: Option<Arc<Mutex<preview::Preview>>>,
    texture: Option<TextureHandle>,
    previous: Option<video::Pic>,
    error: String,
    lens: Option<TextureHandle>,
    drag_pos: Option<Pos2>,
    arrow: Option<usize>,
    recording: Option<usize>,
    armed: bool,
    notice: String,
    release: bool,
    /// Start the settings connection after this frame, when the state is free again.
    enable: bool,
    /// End the connection in order after this frame.
    leave: bool,
    /// Close the window when that is done.
    quit: bool,
}
impl App {
    pub fn with_gl(cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::new(&cc.egui_ctx);
        app.gpu = cc
            .gl
            .as_ref()
            .and_then(|gl| preview::Preview::new(gl).ok())
            .map(|p| Arc::new(Mutex::new(p)));
        // One attempt per start. Repeating a rejected password can lock the camera account.
        if let Some(a) = account::Account::load() {
            app.user = a.user.clone();
            app.pass = a.pass.clone();
            app.cloud = a.cloud.clone();
            app.saved = Some(a);
            app.connect(&cc.egui_ctx, false);
        }
        app
    }
    pub fn new(ctx: &Context) -> Self {
        let mut style = Style::default();
        let mut v = Visuals::dark();
        v.panel_fill = BLACK;
        v.window_fill = SURFACE;
        v.extreme_bg_color = BLACK;
        v.window_stroke = Stroke::new(1f32, LINE);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(48, 90, 30);
        v.selection.stroke = Stroke::new(1f32, GREEN);
        v.widgets.inactive.weak_bg_fill = CTRL;
        v.widgets.inactive.bg_fill = CTRL;
        v.widgets.inactive.bg_stroke = Stroke::new(1f32, LINE);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1f32, LINE);
        v.widgets.active.bg_stroke = Stroke::new(1f32, GREEN);
        v.widgets.hovered.bg_stroke = v.widgets.active.bg_stroke;
        v.widgets.active.fg_stroke.color = GREEN;
        v.widgets.hovered.fg_stroke.color = GREEN;
        v.widgets.inactive.fg_stroke.color = GREEN;
        v.widgets.inactive.corner_radius = 8.into();
        v.widgets.hovered.corner_radius = 8.into();
        v.widgets.active.corner_radius = 8.into();
        style.visuals = v;
        style.spacing.button_padding = vec2(10., 7.);
        style.spacing.item_spacing = vec2(8., 8.);
        style.spacing.interact_size.y = 25.;
        style.spacing.window_margin = 18.into();
        for t in [TextStyle::Body, TextStyle::Button] {
            style.text_styles.insert(t, FontId::proportional(15.));
        }
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(13.));
        // Without this, a light Windows theme replaces the custom colors.
        ctx.set_theme(Theme::Dark);
        ctx.set_style(style);
        let mut app = Self::default();
        app.cfg = parse_settings(&std::fs::read(file("ayarlar.json")).unwrap_or_default());
        app.keys.lock().unwrap().binds = app.cfg.binds;
        app.lens = Some(ctx.load_texture(
            "Lens",
            ColorImage::from_rgba_unmultiplied([256, 256], &icon().rgba),
            TextureOptions::LINEAR,
        ));
        app
    }
    fn save_cfg(&self) {
        let _ = std::fs::write(
            file("ayarlar.json"),
            serde_json::to_vec_pretty(&self.cfg).unwrap(),
        );
    }
    fn connect(&mut self, ctx: &Context, demo: bool) {
        let ip = if demo {
            Ipv4Addr::LOCALHOST
        } else {
            let Some(ip) = self
                .cfg
                .ip
                .trim()
                .parse::<Ipv4Addr>()
                .ok()
                .filter(Ipv4Addr::is_private)
            else {
                self.error = "Kameranın özel ağ IPv4 adresini gir.".into();
                return;
            };
            if self.user.trim().is_empty() || self.pass.is_empty() {
                self.error = "Kamera hesabını ve parolayı gir.".into();
                return;
            }
            self.save_cfg();
            ip
        };
        self.error.clear();
        self.editing = false;
        self.backup = None;
        self.tab = 0;
        self.demo = demo;
        self.drag_pos = None;
        self.shared = Arc::new(Mutex::new(State {
            run: true,
            desk: studio::Desk {
                lib: self.cfg.lib.clone(),
                used: Some(Instant::now()),
                ..Default::default()
            },
            message: "Görüntü bekleniyor…".into(),
            motor: !demo,
            speed: self.cfg.speed.clamp(0.25, 3.),
            ..Default::default()
        }));
        let c = Camera {
            ip,
            user: self.user.trim().into(),
            pass: self.pass.clone(),
            stream: self.cfg.stream.clamp(1, 2),
            demo,
        };
        if !demo {
            ptz::start(c.clone(), self.shared.clone());
            if !self.cloud.is_empty() {
                let open = self.cfg.lib.open;
                tapo::start(ip, self.cloud.clone(), open, self.shared.clone());
            }
            track::start(self.shared.clone());
        }
        // After the settings, because the picture waits until the camera is switched on.
        video::start(c, self.shared.clone(), ctx.clone());
        shortcuts(self.shared.clone(), self.keys.clone(), demo);
    }

    fn artwork(&self, ui: &mut Ui) {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, 485.), Sense::hover());
        let p = ui.painter();
        let c = rect.center() - vec2(0., 26.);
        let scale = (w / 450.).min(1.);
        let radius = 158. * scale;
        for i in (1..=42).rev() {
            let k = i as f32 / 42.;
            let q = (1. - k).powi(2);
            p.circle_filled(
                c,
                radius * (0.75 + k * 0.63),
                Color32::from_rgb(
                    7 + (q * 24.) as u8,
                    9 + (q * 66.) as u8,
                    8 + (q * 10.) as u8,
                ),
            );
        }
        for i in 0..120 {
            let d = Vec2::angled(std::f32::consts::TAU * i as f32 / 120.);
            let major = i % 10 == 0;
            let color = if i % 30 == 0 {
                GREEN
            } else if major {
                SUB
            } else {
                LINE
            };
            p.line_segment(
                [
                    c + d * (radius - if major { 13. } else { 6. }),
                    c + d * radius,
                ],
                Stroke::new(if major { 2f32 } else { 1f32 }, color),
            );
        }
        for x in [-1., 1.] {
            for y in [-1., 1.] {
                let a = c + vec2(x, y) * radius * 1.09;
                for dir in [vec2(-x, 0.), vec2(0., -y)] {
                    p.line_segment([a, a + dir * 19.], Stroke::new(2f32, GREEN));
                }
            }
        }
        p.image(
            self.lens.as_ref().unwrap().id(),
            Rect::from_center_size(c, Vec2::splat(radius * 1.64)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        p.text(
            c + vec2(0., radius + 53.),
            Align2::CENTER_CENTER,
            "Tapo C211",
            FontId::proportional(24.),
            TEXT,
        );
        p.text(
            c + vec2(0., radius + 81.),
            Align2::CENTER_CENTER,
            "RTSP   /   ONVIF",
            FontId::monospace(13.),
            SUB,
        );
    }
    pub(crate) fn setup(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let right = (w * 0.43).clamp(360., 445.);
        let mut go = None;
        ui.add_space(((ui.available_height() - 512.) / 2.).clamp(8., 110.));
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(w - right - 24., 0.),
                Layout::top_down(Align::Min),
                |ui| self.artwork(ui),
            );
            ui.vertical(|ui| {
                ui.set_width(right);
                card(ui, 24, |ui| {
                    ui.label(text("Kameraya bağlan", 26., TEXT).strong());
                    ui.add_space(6.);
                    field(ui, "IP adresi", &mut self.cfg.ip, "192.168.1.120", false);
                    field(ui, "Kamera hesabı", &mut self.user, "Kullanıcı adı", false);
                    field(ui, "Parola", &mut self.pass, "", true);
                    ui.add_space(3.);
                    let half = (ui.available_width() - 8.) / 2.;
                    ui.horizontal(|ui| {
                        for (i, t) in [(1, "Ana akış"), (2, "Düşük bant")] {
                            if btn(ui, t, half, 34., self.cfg.stream == i)
                                .on_hover_text(format!("RTSP /stream{i}"))
                                .clicked()
                            {
                                self.cfg.stream = i;
                            }
                        }
                    });
                    ui.add_space(6.);
                    if fill(ui, "Bağlan", true) {
                        go = Some(false);
                    }
                    if fill(ui, "Kamerasız dene", false) {
                        go = Some(true);
                    }
                    if self.saved.is_some() && ui.button("Kayıtlı hesabı sil").clicked() {
                        account::Account::forget();
                        self.saved = None;
                        self.user.clear();
                        self.pass.clear();
                        self.cloud.clear();
                    }
                    let ip = self.cfg.ip.trim().parse::<Ipv4Addr>().ok();
                    if let Some(ip) = ip.filter(|i| i.is_private() && !self.cloud.is_empty()) {
                        if ui
                            .button("Kapalı kamerayı aç")
                            .on_hover_text("Kamera kapalıyken görüntü gelmez.")
                            .clicked()
                        {
                            self.error.clear();
                            tapo::wake(ip, self.cloud.clone(), self.shared.clone(), ui.ctx().clone());
                        }
                    }
                    let s = self.shared.lock().unwrap();
                    let msg = if self.error.is_empty() {
                        &s.message
                    } else {
                        &self.error
                    };
                    if !msg.is_empty() {
                        ui.colored_label(ALERT, msg);
                    }
                });
            });
        });
        if let Some(d) = go {
            self.connect(ui.ctx(), d);
        }
    }

    fn presets(&mut self, ui: &mut Ui, s: &mut State) {
        ui.horizontal(|ui| {
            heading(ui, "Presetler");
            if s.desk.tour.is_some() {
                status(ui, "Tur açık", true);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if btn(ui, "Düzenle", 86., 28., self.editing).clicked() {
                    self.editing = !self.editing;
                }
                if btn(ui, "Önceki", 78., 28., false)
                    .on_hover_text("Son kadraja dön")
                    .clicked()
                {
                    s.undo_shot();
                }
                if btn(ui, "Sonraki", 78., 28., false).clicked() {
                    s.next_shot();
                }
            });
        });
        let w = (ui.available_width() - 40.) / 6.;
        ui.horizontal(|ui| {
            for i in 0..6 {
                let slot = &s.desk.lib.slots[i];
                let filled = slot.shot.is_some();
                let label = if !filled {
                    format!("+  {}", i + 1)
                } else {
                    let n = slot
                        .name
                        .chars()
                        .take(((w - 14.) / 9.) as usize)
                        .collect::<String>();
                    if n.trim().is_empty() {
                        format!("Plan {}", i + 1)
                    } else {
                        n
                    }
                };
                let tip = if let Some(shot) = slot.shot {
                    format!("{}  ·  {:.2}×  ·  Sağ tıkla düzenle", slot.name, shot.zoom)
                } else {
                    "Mevcut kadrajı kaydet".into()
                };
                let b =
                    btn(ui, &label, w, 36., s.desk.active == Some(i) && filled).on_hover_text(tip);
                if b.clicked() {
                    if filled {
                        s.recall(i);
                    } else {
                        s.save_slot(i);
                    }
                }
                if b.secondary_clicked() {
                    self.editing = true;
                }
            }
        });
    }
    fn manage(&mut self, ctx: &Context) {
        let mut open = self.editing;
        let sh = self.shared.clone();
        Window::new("Presetler")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let mut s = sh.lock().unwrap();
                ui.set_width(490.);
                ui.label(text("Zoom, kadraj, geçiş hızı ve renkler", 14., SUB));
                for i in 0..6 {
                    ui.horizontal(|ui| {
                        caption(ui, &format!("{:02}", i + 1));
                        let slot = &mut s.desk.lib.slots[i];
                        let filled = slot.shot.is_some();
                        ui.add(
                            TextEdit::singleline(&mut slot.name)
                                .char_limit(22)
                                .desired_width(144.)
                                .hint_text("Preset adı"),
                        );
                        let desc = slot
                            .shot
                            .map_or("Boş".into(), |v| format!("{:.1}×", v.zoom));
                        ui.add_sized([50., 30.], Label::new(desc));
                        if btn(
                            ui,
                            if filled { "Güncelle" } else { "Kaydet" },
                            84.,
                            32.,
                            false,
                        )
                        .clicked()
                        {
                            self.backup = Some((i, s.desk.lib.slots[i].clone()));
                            s.save_slot(i);
                        }
                        ui.add_enabled_ui(filled, |ui| {
                            if btn(ui, "Uygula", 72., 32., false).clicked() {
                                s.recall(i);
                            }
                            if btn(ui, "Sil", 44., 32., false).clicked() {
                                self.backup = Some((i, std::mem::take(&mut s.desk.lib.slots[i])));
                                s.manual();
                            }
                        });
                    });
                }
                if let Some((i, ref slot)) = self.backup {
                    if ui
                        .button(format!("{} numaralı değişikliği geri al", i + 1))
                        .clicked()
                    {
                        s.desk.lib.slots[i] = slot.clone();
                        self.backup = None;
                        s.manual();
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Geçiş");
                    if btn(ui, "Yumuşak", 106., 32., !s.desk.lib.cut).clicked() {
                        s.desk.lib.cut = false;
                    }
                    if btn(ui, "Anlık", 76., 32., s.desk.lib.cut).clicked() {
                        s.desk.lib.cut = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Tur aralığı");
                    ui.add(Slider::new(&mut s.desk.lib.interval, 3..=120).suffix(" sn"));
                    let active = s.desk.tour.is_some();
                    let count = s.desk.lib.slots.iter().filter(|p| p.shot.is_some()).count();
                    ui.add_enabled_ui(count >= 2 && !s.desk.privacy, |ui| {
                        if btn(
                            ui,
                            if active {
                                "Turu durdur"
                            } else {
                                "Turu başlat"
                            },
                            136.,
                            34.,
                            active,
                        )
                        .clicked()
                        {
                            if active {
                                s.desk.tour = None;
                            } else {
                                s.desk.tour = Some(Instant::now());
                                s.next_shot();
                            }
                        }
                    });
                });
                ui.small("Tur için en az iki preset kaydet. Motor konumları ayrı yönetilir.");
            });
        self.editing = open;
    }

    fn viewer(&mut self, ui: &mut Ui, s: &mut State, frame: Option<video::Pic>, size: Vec2) {
        if let Some(data) = frame {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let z = s.current_zoom;
            let (x, y) = s.desk.display_center;
            if s.desk.privacy || s.desk.preview_off {
                ui.painter().rect_filled(rect, 10, Color32::BLACK);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    if s.desk.privacy {
                        "Siyah ekran"
                    } else {
                        "Önizleme kapalı"
                    },
                    FontId::proportional(21.),
                    SUB,
                );
                self.drag_pos = None;
                return;
            }
            if response.hovered()
                && s.desk.lib.wheel
                && !self.editing
                && !self.help
                && !self.show_keys
            {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() > 0.1 {
                    ui.input_mut(|i| i.smooth_scroll_delta.y = 0.);
                    act(s, if scroll > 0. { 4 } else { 5 });
                }
            }
            if ui.is_rect_visible(rect) {
                if let Some(gpu) = &self.gpu {
                    ui.painter()
                        .add(preview::Preview::draw(
                            gpu.clone(),
                            rect,
                            ui.clip_rect().intersect(ui.ctx().screen_rect()),
                            data,
                            (x, y),
                            z,
                        ));
                } else {
                    if self
                        .previous
                        .as_ref()
                        .is_none_or(|p| !p.same(&data))
                    {
                        let mut im = ColorImage::new([W, H], Color32::BLACK);
                        for (i, p) in im.pixels.iter_mut().enumerate() {
                            let [r, g, b] = data.pixel(i % W * data.w / W, i / W * data.h / H);
                            *p = Color32::from_rgb(r, g, b);
                        }
                        if let Some(tex) = &mut self.texture {
                            tex.set(im, TextureOptions::LINEAR);
                        } else {
                            self.texture =
                                Some(ui.ctx().load_texture("preview", im, TextureOptions::LINEAR));
                        }
                        self.previous = Some(data);
                    }
                    let uv = Rect::from_center_size(pos2(x, y), Vec2::splat(1. / z));
                    ui.painter().image(
                        self.texture.as_ref().unwrap().id(),
                        rect,
                        uv,
                        Color32::WHITE,
                    );
                }
            }
            overlay(ui, rect, s);
            if z > 1. {
                // A press, movement and release can arrive in a single paint cycle.
                if !self.help && !self.show_keys && !self.editing {
                    ui.input(|input| {
                        for ev in &input.events {
                            match *ev {
                                Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    pressed: true,
                                    ..
                                } => self.drag_pos = rect.contains(pos).then_some(pos),
                                Event::PointerMoved(pos)
                                | Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    pressed: false,
                                    ..
                                } => {
                                    if let Some(prev) = self.drag_pos {
                                        let d = pos - prev;
                                        if d != Vec2::ZERO {
                                            video::drag(s, (d.x / size.x, d.y / size.y));
                                        }
                                        self.drag_pos = Some(pos);
                                    }
                                    if matches!(ev, Event::PointerButton { .. }) {
                                        self.drag_pos = None;
                                    }
                                }
                                Event::PointerGone | Event::WindowFocused(false) => {
                                    self.drag_pos = None
                                }
                                _ => {}
                            }
                        }
                        if !input.pointer.primary_down() {
                            self.drag_pos = None;
                        }
                    });
                } else {
                    self.drag_pos = None;
                }
                if self.drag_pos.is_some() {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                } else if response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                if response.double_clicked() {
                    s.manual();
                    s.pan = (0.5, 0.5);
                    s.mode = 0;
                    s.target = None;
                    s.command = None;
                }
            } else {
                self.drag_pos = None;
            }
        } else {
            ui.allocate_ui_with_layout(
                size,
                Layout::centered_and_justified(Direction::TopDown),
                |ui| {
                    ui.spinner();
                },
            );
        }
    }
    pub(crate) fn studio(&mut self, ui: &mut Ui) {
        let sh = self.shared.clone();
        let mut s = sh.lock().unwrap();
        let frame = s.frame.clone();
        let live = frame.is_some();
        let width = ui.available_width() - 305.;
        ui.add_space(2.);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    status(
                        ui,
                        if s.desk.cam.off {
                            "Kamera kapalı"
                        } else if s.lost {
                            "Yeniden bağlanıyor"
                        } else if s.desk.privacy {
                            "Siyah ekran"
                        } else if s.desk.frozen.is_some() {
                            "Donuk"
                        } else if self.demo {
                            "Deneme"
                        } else if live {
                            "Canlı"
                        } else {
                            "Bağlanıyor"
                        },
                        live && !s.lost && !s.desk.cam.off,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (w, h) = frame.as_ref().map_or((W, H), |p| (p.w, p.h));
                        caption(ui, &format!("{w} × {h}   /   {} fps", s.fps));
                        if s.current_zoom > 1. && width > 450. {
                            caption(ui, "Sürükle · Çift tıkla ortala    ");
                        }
                    });
                });
                let size = vec2(width, (width * 9. / 16.).round());
                self.viewer(ui, &mut s, frame, size);
                action_bar(ui, &mut s);
                ui.add_space(4.);
                card(ui, 10, |ui| {
                    let w = ui.available_width();
                    ui.horizontal(|ui| {
                        ui.label(text("Zoom", 16., TEXT).strong());
                        ui.label(text(&format!("{:.2}×", s.zoom), 16., GREEN).monospace());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for i in (6..10).rev() {
                                if btn(ui, LABELS[i], 49., 30., s.zoom == PRESETS[i - 6]).clicked()
                                {
                                    act(&mut s, i);
                                }
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        if btn(ui, "−", 36., 30., false).clicked() {
                            act(&mut s, 5);
                        }
                        ui.spacing_mut().slider_width = w - 88.;
                        if ui
                            .add(
                                Slider::new(&mut s.zoom, 1.0..=10.0)
                                    .step_by(0.05)
                                    .show_value(false)
                                    .trailing_fill(true),
                            )
                            .changed()
                        {
                            s.manual();
                        }
                        if btn(ui, "+", 36., 30., false).clicked() {
                            act(&mut s, 4);
                        }
                    });
                });
                self.presets(ui, &mut s);
            });
            ui.add_space(2.);
            ui.vertical(|ui| {
                ui.set_width(286.);
                ui.horizontal(|ui| {
                    for (i, t) in ["Kamera", "Renk", "Araçlar"].iter().enumerate() {
                        if btn(ui, t, 89., 34., self.tab == i).clicked() {
                            self.tab = i;
                        }
                    }
                });
                match self.tab {
                    1 => card(ui, 16, |ui| looks(ui, &mut s)),
                    2 => card(ui, 16, |ui| options(ui, &mut s, self.demo)),
                    _ => {
                        card(ui, 12, |ui| {
                            ui.horizontal(|ui| {
                                heading(ui, "Yön");
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if self.demo {
                                        caption(ui, "Test modu");
                                    } else if s.ptz == "ONVIF hazır" {
                                        status(ui, "ONVIF", true);
                                    }
                                });
                            });
                            ui.add_enabled_ui(
                                live && !self.demo && !s.desk.privacy && s.desk.frozen.is_none(),
                                |ui| {
                                    for row in [[9, 2, 9], [0, 8, 1], [9, 3, 9]] {
                                        ui.horizontal(|ui| {
                                            ui.add_space(8.);
                                            for i in row {
                                                if i == 9 {
                                                    ui.allocate_space(vec2(70., 34.));
                                                } else if i == 8 {
                                                    if btn(ui, "Dur", 70., 34., false).clicked() {
                                                        s.desk.stop = true;
                                                        s.manual();
                                                        s.stop_follow();
                                                        s.mode = 0;
                                                        s.target = None;
                                                        s.command = None;
                                                    }
                                                } else {
                                                    let b = btn(ui, LABELS[i], 70., 34., false);
                                                    let known = self.arrow == Some(i);
                                                    // egui ends a click after 0.8 s, so a long
                                                    // press follows the mouse button itself.
                                                    let down = b.is_pointer_button_down_on()
                                                        || known
                                                            && ui.input(|i| i.pointer.primary_down());
                                                    if (down || b.clicked()) && !known {
                                                        act(&mut s, i);
                                                    }
                                                    if down {
                                                        self.arrow = Some(i);
                                                        s.hold = Some((ARROWS[i], Instant::now()));
                                                        ui.ctx().request_repaint();
                                                    } else if known {
                                                        self.arrow = None;
                                                        s.hold = None;
                                                    }
                                                }
                                            }
                                        });
                                    }
                                },
                            );
                            if !self.demo && s.ptz != "ONVIF hazır" {
                                ui.small(&s.ptz);
                            }
                        });
                        card(ui, 12, |ui| {
                            heading(ui, "Takip");
                            ui.add_enabled_ui(!self.demo && live, |ui| {
                                ui.horizontal(|ui| {
                                    for (i, t) in ["Kapalı", "Kişi", "Yüz"].iter().enumerate() {
                                        if btn(ui, t, 78., 34., s.mode == i as u8).clicked() {
                                            s.manual();
                                            s.mode = i as u8;
                                            s.pan = (0.5, 0.5);
                                            s.desk.ease = true;
                                            s.target = None;
                                            s.command = None;
                                            s.ai_error = false;
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut s.motor, "Motorla takip");
                                    ui.checkbox(&mut s.desk.lib.fast, "Hızlı takip").on_hover_text(
                                        "Daha sık bakar ve daha erken döner. Motor daha çok çalışır, işlemci yükü artar.",
                                    );
                                });
                            });
                            if s.stepped() && live {
                                ui.small("Kamera açısı okunamıyor. Adımlı takip kullanılıyor, yeniden denenecek.");
                            }
                            if s.ai_error {
                                ui.colored_label(ALERT, "Model açılamadı.");
                            } else if s.mode != 0 {
                                if !s.motor && s.zoom == 1. {
                                    ui.small("Takip için yakınlaştır.");
                                } else {
                                    status(
                                        ui,
                                        if s.target.is_some() {
                                            "Hedef bulundu"
                                        } else {
                                            "Aranıyor"
                                        },
                                        s.target.is_some(),
                                    );
                                }
                            }
                        });
                        if !self.demo {
                            card(ui, 12, |ui| spots(ui, &mut s, &mut self.spot, live));
                            card(ui, 12, |ui| self.camera(ui, &mut s));
                        }
                        card(ui, 12, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(text("Zoom hızı", 15., TEXT));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if btn(ui, "1×", 39., 25., false)
                                        .on_hover_text("Varsayılan hız")
                                        .clicked()
                                    {
                                        s.speed = 1.;
                                        self.cfg.speed = 1.;
                                        self.save_cfg();
                                    }
                                    ui.label(
                                        text(&format!("{:.2}×", s.speed), 15., GREEN).monospace(),
                                    );
                                });
                            });
                            ui.spacing_mut().slider_width = ui.available_width();
                            let r = ui.add(
                                Slider::new(&mut s.speed, 0.25..=3.)
                                    .step_by(0.05)
                                    .show_value(false)
                                    .trailing_fill(true),
                            );
                            if r.changed() {
                                self.cfg.speed = s.speed;
                            }
                            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                                self.save_cfg();
                            }
                        });
                    }
                }
                card(ui, 16, |ui| {
                    status(ui, "OBS Virtual Camera", s.cast);
                    ui.add_enabled_ui(live, |ui| {
                        if fill(
                            ui,
                            if s.cast {
                                "Sanal kamerayı durdur"
                            } else {
                                "Sanal kamerayı başlat"
                            },
                            !s.cast,
                        ) {
                            if !s.cast && !driver::installed() {
                                self.help = true;
                            } else {
                                s.cast = !s.cast;
                                s.obs_error = false;
                            }
                        }
                    });
                    if s.obs_error {
                        ui.colored_label(ALERT, "OBS çıkışı kullanımda.");
                    }
                });
                if fill(ui, "Bağlantıyı kes", false) {
                    if s.desk.lib.shut && !self.demo {
                        self.leave = true;
                        return;
                    }
                    s.run = false;
                    s.cast = false;
                    s.frame = None;
                    s.message.clear();
                    self.previous = None;
                    self.texture = None;
                }
            });
        });
    }
    /// Settings inside the camera.
    fn camera(&mut self, ui: &mut Ui, s: &mut State) {
        heading(ui, "Kamera ayarları");
        ui.label(text("Görüntüdeki yazılar", 14., SUB));
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.desk.lib.clock, "Tarih ve saat");
            ui.checkbox(&mut s.desk.lib.logo, "Tapo yazısı");
        });
        let cam = &mut s.desk.cam;
        if cam.known {
            if let Some(now) = cam.want_night.or(cam.night) {
                ui.label(text("Gece modu", 14., SUB));
                ui.horizontal(|ui| {
                    for (i, t) in ["Otomatik", "Açık", "Kapalı"].iter().enumerate() {
                        if btn(ui, t, 78., 32., now == i as u8).clicked() {
                            cam.want_night = Some(i as u8);
                        }
                    }
                });
            }
            let off = cam.want_off.unwrap_or(cam.off);
            if fill(ui, if off { "Kamerayı aç" } else { "Kamerayı kapat" }, off) {
                cam.want_off = Some(!off);
            }
        } else if !cam.alive {
            ui.small("Gece modu ve kamerayı kapatma için Tapo uygulamasına girdiğin TP-Link hesabının şifresi gerekir. Şifre ağa gönderilmez, bu bilgisayarda şifreli saklanır.");
            ui.add(
                TextEdit::singleline(&mut self.draft)
                    .password(!self.reveal)
                    .hint_text("TP-Link şifresi")
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(12, 8)),
            );
            ui.checkbox(&mut self.reveal, "Şifreyi göster");
            if cam.rejected {
                ui.small("Bu, Kadraj'a girişteki kamera hesabı şifresi değil. Kamerayı Tapo uygulamasına ekleyen TP-Link hesabının şifresi gerekir. Google veya Apple ile giriyorsan önce Tapo'da şifre belirle.");
            }
            ui.add_enabled_ui(!self.draft.is_empty(), |ui| {
                if fill(ui, "Etkinleştir", false) {
                    self.cloud = std::mem::take(&mut self.draft);
                    self.enable = true;
                }
            });
        }
        if !s.desk.cam.msg.is_empty() {
            ui.small(&s.desk.cam.msg);
        }
    }
    fn bindings(&mut self, ctx: &Context) {
        let old = self.cfg.binds;
        let mut open = self.show_keys;
        Window::new("Kısayollar")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(410.);
                ui.label(text("Atamak için tıkla. İptal için Esc.", 14., SUB));
                ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 255.).clamp(200., 490.))
                    .show(ui, |ui| {
                        for i in 0..N {
                            ui.horizontal(|ui| {
                                ui.add_sized([112., 31.], Label::new(LABELS[i]));
                                let active = self.recording == Some(i);
                                let label = if active {
                                    "Tuşa bas…".into()
                                } else {
                                    self.cfg.binds[i].label()
                                };
                                if btn(ui, &label, 215., 31., active).clicked() {
                                    self.recording = Some(i);
                                    self.armed = false;
                                    self.notice.clear();
                                }
                                if btn(ui, "×", 32., 31., false)
                                    .on_hover_text("Atamayı sil")
                                    .clicked()
                                {
                                    self.cfg.binds[i] = Bind::default();
                                    self.recording = None;
                                    self.notice.clear();
                                }
                            });
                        }
                    });
                if !self.notice.is_empty() {
                    ui.colored_label(ALERT, &self.notice);
                }
                if fill(ui, "Varsayılanlara dön", false) {
                    self.cfg.binds = defaults();
                    self.recording = None;
                    self.notice.clear();
                }
            });
        self.show_keys = open;
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.recording = None;
            self.notice.clear();
        }
        if let Some(i) = self.recording {
            ctx.request_repaint_after(ms(12));
            if ctx.input(|i| i.focused) {
                if let Some(b) = Bind::capture().or_else(|| Bind::event(ctx)) {
                    if self.armed {
                        self.armed = false;
                        if let Some(j) = (0..N).find(|&j| j != i && self.cfg.binds[j] == b) {
                            self.notice = format!("Bu tuş kullanımda  /  {}", LABELS[j]);
                        } else {
                            self.cfg.binds[i] = b;
                            self.recording = None;
                            self.notice.clear();
                        }
                    }
                } else {
                    self.armed = true;
                }
            }
        }
        if self.cfg.binds != old {
            self.keys.lock().unwrap().binds = self.cfg.binds;
            self.save_cfg();
        }
    }
}

/// The list of saved camera angles.
fn spots(ui: &mut Ui, s: &mut State, name: &mut String, live: bool) {
    ui.horizontal(|ui| {
        heading(ui, "Konumlar");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let home = s.home().is_some();
            ui.add_enabled_ui(live && home && !s.desk.privacy, |ui| {
                if btn(ui, "Beklemeye dön", 122., 28., false).clicked() {
                    s.go_home();
                }
            });
        });
    });
    let (mut go, mut gone) = (None, None);
    let lib = &mut s.desk.lib;
    for (i, spot) in lib.spots.iter().enumerate() {
        ui.horizontal(|ui| {
            let home = lib.home == Some(i);
            let label: String = spot.name.chars().take(11).collect();
            if btn(ui, &label, 94., 30., false).on_hover_text(format!("{}  ·  Bu konuma git", spot.name)).clicked() {
                go = Some(spot.at);
            }
            let start = lib.start == Some(i);
            if btn(ui, "Başla", 54., 30., start)
                .on_hover_text("Bağlanınca kamera buraya döner")
                .clicked()
            {
                lib.start = (!start).then_some(i);
            }
            if btn(ui, "Bekle", 54., 30., home)
                .on_hover_text("Kamera boşta kalınca burada bekler")
                .clicked()
            {
                lib.home = (!home).then_some(i);
            }
            if btn(ui, "×", 28., 30., false).on_hover_text("Konumu sil").clicked() {
                gone = Some(i);
            }
        });
    }
    if !lib.spots.is_empty() {
        ui.small("Başla: uygulama bağlanınca buraya döner. Bekle: kullanılmayınca burada durur.");
    }
    if let Some(i) = gone {
        lib.spots.remove(i);
        for mark in [&mut lib.home, &mut lib.start] {
            *mark = mark.filter(|&h| h != i).map(|h| h - (h > i) as usize);
        }
    }
    ui.add_enabled_ui(live && s.precise, |ui| {
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(name)
                    .char_limit(18)
                    .hint_text("Konum adı")
                    .desired_width(138.)
                    .margin(Margin::symmetric(8, 6)),
            );
            if btn(ui, "Burayı ekle", 96., 30., false).clicked() {
                s.desk.add = Some(std::mem::take(name));
            }
        });
    });
    if s.home().is_some() {
        ui.label(text("Kullanılmayınca dönme süresi", 14., SUB));
        ui.horizontal(|ui| {
            for (v, t) in [(0, "Kapalı"), (60, "1 dk"), (300, "5 dk"), (900, "15 dk")] {
                if btn(ui, t, 58., 28., s.desk.lib.idle == v).clicked() {
                    s.desk.lib.idle = v;
                    s.desk.used = Some(Instant::now());
                }
            }
        });
        // Switching the camera off includes this turn.
        if !s.desk.lib.shut {
            ui.checkbox(&mut s.desk.lib.home_exit, "Bağlantı kapanınca da dön");
        }
    }
    if let Some(at) = go {
        if !s.desk.privacy && s.desk.frozen.is_none() {
            s.visit(at);
        }
    }
}
fn action_bar(ui: &mut Ui, s: &mut State) {
    let w = (ui.available_width() - 24.) / 4.;
    ui.horizontal(|ui| {
        if btn(
            ui,
            if s.desk.privacy {
                "Görüntüyü aç"
            } else {
                "Siyah ekran"
            },
            w,
            34.,
            s.desk.privacy,
        )
        .on_hover_text("Görüntüyü karartır. Kayıt sürer.")
        .clicked()
        {
            s.privacy();
        }
        if btn(
            ui,
            if s.desk.frozen.is_some() {
                "Devam"
            } else {
                "Dondur"
            },
            w,
            34.,
            s.desk.frozen.is_some(),
        )
        .clicked()
        {
            s.freeze();
        }
        let photo = s
            .desk
            .photo
            .map(|at| {
                format!(
                    "İptal  {} sn",
                    at.saturating_duration_since(Instant::now()).as_secs() + 1
                )
            })
            .unwrap_or_else(|| "Fotoğraf".to_owned());
        if btn(ui, &photo, w, 34., s.desk.photo.is_some())
            .on_hover_text("PNG olarak kaydet")
            .clicked()
        {
            s.capture();
        }
        let rec = if s.desk.finalizing {
            "Bitiriliyor".into()
        } else if s.desk.record {
            let t = s.desk.started.map_or(0, |t| t.elapsed().as_secs());
            format!("Durdur {:02}:{:02}", t / 60, t % 60)
        } else {
            "Video kaydı".into()
        };
        if btn(ui, &rec, w, 34., s.desk.record)
            .on_hover_text("Yerel MKV · ses yok")
            .clicked()
        {
            s.toggle_record();
        }
    });
}
fn overlay(ui: &Ui, r: Rect, s: &State) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let c = r.center();
    let l = &s.desk.lib;
    if l.grid {
        for scale in [1. / 3., 2. / 3.] {
            let x = r.left() + scale * r.width();
            let y = r.top() + scale * r.height();
            let line = Stroke::new(1f32, Color32::from_white_alpha(145));
            p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], line);
            p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], line);
        }
    }
    if l.safe {
        p.rect_stroke(
            Rect::from_center_size(c, r.size() * 0.9),
            0,
            Stroke::new(1f32, Color32::from_white_alpha(200)),
            StrokeKind::Inside,
        );
    }
    if l.cross {
        for v in [vec2(14., 0.), vec2(0., 14.)] {
            p.line_segment([c - v, c + v], Stroke::new(2f32, GREEN));
        }
    }
    if s.lost {
        let bar = Rect::from_center_size(
            r.center_top() + vec2(0., 27.),
            vec2((r.width() - 12.).min(400.), 34.),
        );
        p.rect_filled(bar, 8, BLACK);
        p.text(
            bar.center(),
            Align2::CENTER_CENTER,
            if s.desk.cam.off {
                "Kamera kapalı. Kamera ayarlarından açabilirsin."
            } else {
                "Bağlantı koptu. Yeniden bağlanılıyor…"
            },
            FontId::proportional(14.),
            ALERT,
        );
    }
    if s.desk.record {
        let at = r.left_top() + vec2(16., 16.);
        p.circle_filled(at, 6., Color32::LIGHT_RED);
    }
    if let Some(t) = s.desk.photo {
        let left = t.saturating_duration_since(Instant::now()).as_secs() + 1;
        p.circle_filled(c, 32., BLACK);
        p.text(
            c,
            Align2::CENTER_CENTER,
            left.to_string(),
            FontId::proportional(32.),
            GREEN,
        );
    }
    if let Some((_, msg)) = s
        .desk
        .toast
        .as_ref()
        .filter(|(t, _)| t.elapsed() < ms(3000))
    {
        let bar = Rect::from_center_size(
            r.center_bottom() - vec2(0., 25.),
            vec2((r.width() - 12.).min(420.), 34.),
        );
        p.rect_filled(bar, 8, BLACK);
        p.text(
            bar.center(),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(14.),
            GREEN,
        );
    }
}
fn looks(ui: &mut Ui, s: &mut State) {
    let initial = s.desk.lib.look;
    let a = &mut s.desk.lib.look;
    heading(ui, "Görüntü");
    ui.horizontal(|ui| {
        ui.checkbox(&mut a.mirror, "Aynala");
        ui.checkbox(&mut a.invert, "Dikey çevir");
    });
    for (label, v, range) in [
        ("Parlaklık", &mut a.light, -80..=80),
        ("Kontrast", &mut a.contrast, -80..=100),
        ("Doygunluk", &mut a.saturation, -100..=100),
        ("Sıcaklık", &mut a.warmth, -40..=40),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized([84., 24.], Label::new(label));
            ui.spacing_mut().slider_width = 108.;
            ui.add(Slider::new(v, range));
        });
    }
    ui.separator();
    for row in 0..2 {
        ui.horizontal(|ui| {
            for i in row * 2..row * 2 + 2 {
                let (label, l, c, sat, t) = [
                    ("Doğal", 0, 0, 0, 0),
                    ("Canlı", 4, 12, 25, 0),
                    ("Sıcak", 6, 4, 4, 10),
                    ("Siyah beyaz", 0, 10, -100, 0),
                ][i];
                if btn(
                    ui,
                    label,
                    120.,
                    32.,
                    (a.light, a.contrast, a.saturation, a.warmth) == (l, c, sat, t),
                )
                .clicked()
                {
                    a.light = l;
                    a.contrast = c;
                    a.saturation = sat;
                    a.warmth = t;
                }
            }
        });
    }
    if fill(ui, "Görüntüyü sıfırla", false) {
        *a = Default::default();
    }
    if *a != initial {
        s.manual();
    }
}
fn options(ui: &mut Ui, s: &mut State, demo: bool) {
    let known = s.desk.cam.known;
    let lib = &mut s.desk.lib;
    heading(ui, "Açılış ve kapanış");
    ui.checkbox(&mut lib.open, "Açılışta kamerayı aç ve dön")
        .on_hover_text("Bağlanınca kamera açılır ve Başla seçili konuma döner.");
    if lib.open && lib.start.is_none() {
        ui.small("Kamera bölümünde bir konum için Başla seç. Yoksa kamera açılır ama dönmez.");
    }
    ui.checkbox(&mut lib.shut, "Çıkışta dön ve kamerayı kapat")
        .on_hover_text("Bağlantı kesilirken veya pencere kapanırken kamera Bekle seçili konuma döner ve kapanır.");
    if lib.shut && lib.home.is_none() {
        ui.small("Kamera bölümünde bir konum için Bekle seç. Yoksa kamera olduğu yerde kapanır.");
    }
    if !known && !demo && (lib.open || lib.shut) {
        ui.small("Kamerayı açıp kapatmak için Kamera bölümünde TP-Link şifresi gerekir.");
    }
    ui.separator();
    heading(ui, "Önizleme");
    ui.horizontal(|ui| {
        ui.checkbox(&mut lib.grid, "Izgara");
        ui.checkbox(&mut lib.cross, "Merkez");
        ui.checkbox(&mut lib.safe, "Sınır");
    });
    ui.checkbox(&mut lib.wheel, "Tekerlekle zoom");
    ui.checkbox(&mut s.desk.preview_off, "Önizlemeyi kapat")
        .on_hover_text("Sanal çıkış ve kayıt devam eder.");
    ui.separator();
    heading(ui, "Fotoğraf zamanlayıcı");
    ui.horizontal(|ui| {
        for n in [0, 3, 5, 10] {
            if btn(
                ui,
                if n == 0 {
                    "Anlık"
                } else if n == 3 {
                    "3 sn"
                } else if n == 5 {
                    "5 sn"
                } else {
                    "10 sn"
                },
                56.,
                31.,
                lib.delay == n,
            )
            .clicked()
            {
                lib.delay = n;
            }
        }
    });
    if fill(ui, "Medya klasörünü aç", false) {
        let path = media::folder();
        if std::fs::create_dir_all(&path).is_ok() {
            let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
        }
    }
    ui.separator();
    ui.collapsing("Motor ve takip", |ui| {
        ui.label("Hareket süresi");
        ui.add(
            Slider::new(&mut lib.step, 60..=600)
                .step_by(10.)
                .suffix(" ms"),
        );
        ui.horizontal(|ui| {
            ui.checkbox(&mut lib.flip_x, "Ters X");
            ui.checkbox(&mut lib.flip_y, "Ters Y");
        });
        ui.label("Merkez toleransı");
        ui.add(
            Slider::new(&mut lib.threshold, 0.06..=0.35)
                .custom_formatter(|v, _| format!("%{:.0}", v * 100.)),
        );
        ui.label("Algılama aralığı");
        ui.add(Slider::new(&mut lib.cadence, 90..=500).suffix(" ms"))
            .on_hover_text("Daha uzun aralık CPU yükünü azaltır.");
    });
    ui.collapsing("Kamera konumları", |ui| {
        if demo {
            ui.small("Gerçek kamera bağlantısı gerekir.");
            return;
        }
        if fill(ui, "ONVIF konumlarını getir", false) {
            s.desk.refresh = true;
            s.desk.position_msg = "Sorgulanıyor…".into();
        }
        if !s.desk.position_msg.is_empty() {
            ui.small(&s.desk.position_msg);
        }
        let mut dest = None;
        for (name, token) in &s.desk.positions {
            if ui.button(format!("Git  ·  {name}")).clicked() {
                dest = Some(token.clone());
            }
        }
        if dest.is_some() && !s.desk.privacy && s.desk.frozen.is_none() {
            s.stop_follow();
            s.manual();
            s.desk.goto = dest;
        }
    });
}

impl eframe::App for App {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(gl), Some(gpu)) = (gl, &self.gpu) {
            gpu.lock().unwrap().destroy(gl);
        }
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        ctx.request_repaint_after(ms(350));
        let (run, leaving, shut) = {
            let s = self.shared.lock().unwrap();
            let shut = s.run && s.desk.lib.shut && !self.demo;
            (s.run, s.desk.leaving.clone().filter(|_| s.run), shut)
        };
        // Closing the window also switches the camera off. A second click closes at once.
        if ctx.input(|i| i.viewport().close_requested()) && shut && !self.quit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.quit = true;
            self.leave = true;
        }
        if std::mem::take(&mut self.leave) {
            leave::start(self.shared.clone(), ctx.clone());
        }
        if !run || leaving.is_some() {
            self.editing = false;
            self.large = false;
            self.previous = None;
            self.texture = None;
        }
        if !run && std::mem::take(&mut self.quit) {
            // If the camera is still on, the window stays and says so.
            if !self.shared.lock().unwrap().desk.failed {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.large = false;
            self.editing = false;
            self.help = false;
        }
        if run {
            let mut s = self.shared.lock().unwrap();
            if s.desk.lib != self.cfg.lib || s.speed != self.cfg.speed {
                self.cfg.lib = s.desk.lib.clone();
                self.cfg.speed = s.speed;
                self.dirty = Some(Instant::now());
            }
            if s.desk.privacy || s.desk.preview_off {
                self.large = false;
            }
            // A picture proves that the camera accepted the account.
            if !self.demo && s.frame.is_some() {
                // The TP-Link password is kept once the camera accepted it.
                let old = self.saved.as_ref().map(|a| a.cloud.clone());
                let a = account::Account {
                    user: self.user.trim().into(),
                    pass: self.pass.clone(),
                    cloud: if s.desk.cam.known {
                        self.cloud.clone()
                    } else if s.desk.cam.rejected {
                        String::new()
                    } else {
                        old.unwrap_or_default()
                    },
                };
                if self.saved.as_ref() != Some(&a) {
                    if !a.save() {
                        s.notify("Hesap kaydedilemedi");
                    }
                    self.saved = Some(a);
                }
            }
            if s.desk
                .toast
                .as_ref()
                .is_some_and(|(t, _)| t.elapsed() > ms(3000))
            {
                s.desk.toast = None;
            }
        }
        if std::mem::take(&mut self.enable) && run {
            if let Ok(ip) = self.cfg.ip.trim().parse() {
                tapo::start(ip, self.cloud.clone(), false, self.shared.clone());
            }
        }
        if self.dirty.is_some_and(|t| t.elapsed() > ms(380)) {
            self.save_cfg();
            self.dirty = None;
        }
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BLACK)
                    .inner_margin(Margin::symmetric(26, 19)),
            )
            .show(ctx, |ui| {
                if self.large {
                    let sh = self.shared.clone();
                    let mut s = sh.lock().unwrap();
                    let frame = s.frame.clone();
                    ui.horizontal(|ui| {
                        if btn(ui, "Geri  ·  Esc", 108., 32., false).clicked() {
                            self.large = false;
                        }
                        if btn(ui, "Siyah ekran", 118., 32., false).clicked() {
                            s.privacy();
                        }
                        status(
                            ui,
                            if s.cast {
                                "Sanal kamera açık"
                            } else {
                                "Önizleme"
                            },
                            s.cast,
                        );
                        if s.desk.record {
                            ui.colored_label(ALERT, "Kayıt");
                        }
                    });
                    let w = ui.available_width().min(ui.available_height() * 16. / 9.);
                    ui.vertical_centered(|ui| {
                        self.viewer(ui, &mut s, frame, vec2(w, w * 9. / 16.))
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    ui.add(Image::new((
                        self.lens.as_ref().unwrap().id(),
                        Vec2::splat(40.),
                    )));
                    ui.label(text("Kadraj", 24., TEXT).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if btn(ui, "Kısayollar", 100., 34., self.show_keys).clicked() {
                            self.show_keys = !self.show_keys;
                        }
                        if run {
                            if btn(ui, "Büyüt", 78., 34., false).clicked() {
                                self.large = true;
                                self.help = false;
                                self.show_keys = false;
                                self.editing = false;
                            }
                            if btn(ui, "Üstte tut", 91., 34., self.pinned).clicked() {
                                self.pinned = !self.pinned;
                                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                                    if self.pinned {
                                        WindowLevel::AlwaysOnTop
                                    } else {
                                        WindowLevel::Normal
                                    },
                                ));
                            }
                        }
                        if btn(ui, "Kurulum", 92., 34., self.help).clicked() {
                            self.help = !self.help;
                        }
                    });
                });
                ui.add_space(4.);
                ui.separator();
                ScrollArea::vertical().show(ui, |ui| {
                    if let Some(step) = &leaving {
                        ui.add_space((ui.available_height() / 3.).max(60.));
                        ui.vertical_centered(|ui| {
                            ui.add(Spinner::new().size(34.).color(GREEN));
                            ui.add_space(8.);
                            ui.label(text(step, 22., TEXT).strong());
                            ui.label(text("Bitince bağlantı kendiliğinden kesilir.", 14., SUB));
                            ui.add_space(8.);
                            if btn(ui, "Hemen kes", 130., 34., false)
                                .on_hover_text("Kamera açık kalabilir")
                                .clicked()
                            {
                                let mut s = self.shared.lock().unwrap();
                                s.run = false;
                                s.frame = None;
                                s.message.clear();
                            }
                        });
                    } else if run {
                        self.studio(ui);
                    } else {
                        self.setup(ui);
                    }
                });
            });
        Window::new("Kurulum").open(&mut self.help).default_width(388.).collapsible(false).show(ctx,|ui|{
 heading(ui,"1   Yerel ağ");ui.label("C211’i Tapo ile 2,4 GHz Wi-Fi ağına ekle. Bilgisayarını aynı ağa bağla.");
 heading(ui,"2   Kamera hesabı");ui.label("Tapo > Kamera ayarları > Gelişmiş ayarlar > Kamera hesabı bölümünde kullanıcı ve parola oluştur. Me > Third-Party Services > Third-Party Compatibility ayarını aç.");
 heading(ui,"3   Bağlantı");ui.label("Cihaz bilgilerindeki IP adresini ve kamera hesabını gir. Hesap ilk görüntüden sonra şifreli olarak kaydedilir ve sonraki açılışta kendiliğinden bağlanılır.");
 caption(ui,"RTSP 554   /   ONVIF 2020");ui.label("Modemde port yönlendirmesi açma.");
 heading(ui,"4   Sanal kamera");driver::guide(ui);
 });
        if self.editing {
            self.manage(ctx);
        }
        if self.show_keys {
            self.release = true;
            self.bindings(ctx);
        } else {
            self.recording = None;
            if self.release && Bind::capture().is_none() {
                self.release = false;
            }
        }
        let mut s = self.shared.lock().unwrap();
        let mut keys = self.keys.lock().unwrap();
        keys.paused = self.release || self.help || self.editing || ctx.wants_keyboard_input();
        if run && s.frame.is_some() && !keys.paused && ctx.input(|i| i.focused) {
            if let Some(b) = Bind::event(ctx) {
                if let Some(i) = keys.binds.iter().position(|v| *v == b) {
                    if (!self.demo || i >= 4)
                        && !keys
                            .recent
                            .is_some_and(|(j, t)| j == i && t.elapsed() < ms(65))
                    {
                        act(&mut s, i);
                        keys.recent = Some((i, Instant::now()));
                    }
                }
            }
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if self.dirty.is_some() {
            self.save_cfg();
        }
        {
            self.shared.lock().unwrap().run = false;
        }
        // FFmpeg may still have to start and finish the file.
        for i in 0..240 {
            let s = self.shared.lock().unwrap();
            // The motor gets a moment to turn to the waiting position.
            if s.desk.started.is_none() && (!s.desk.motor_live || i > 80) {
                break;
            }
            drop(s);
            thread::sleep(ms(25));
        }
    }
}
#[test]
fn settings_upgrade() {
    let mut s =
        parse_settings(br#"{"ip":"192.168.1.222","keys":[65,66,67,68,69,70,71],"stream":2}"#);
    assert_eq!(s.binds[0].label(), "Ctrl + Alt + A");
    assert_eq!(s.stream, 2);
    s.binds[7] = Bind { key: 118, mods: 4 };
    s.binds[8] = Bind { key: 75, mods: 0 };
    let reload = parse_settings(&serde_json::to_vec(&s).unwrap());
    assert_eq!(reload.binds[7].label(), "Shift + F7");
    assert_eq!(reload.binds[8].label(), "K");
}
/// Closes a real window and checks that it stays until the camera is off. Neither the settings
/// nor the account are written: both are equal to what the app would save.
#[test]
#[ignore = "Opens a window for some seconds"]
fn window_waits_for_the_camera() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    struct Probe {
        app: App,
        begin: Instant,
        step: u8,
        log: Arc<Mutex<Vec<&'static str>>>,
    }
    impl Drop for Probe {
        fn drop(&mut self) {
            self.log.lock().unwrap().push("closed");
        }
    }
    impl eframe::App for Probe {
        fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
            for e in ctx.input(|i| i.events.clone()) {
                if let (Event::Screenshot { image, .. }, Some(dir)) = (e, std::env::var_os("KADRAJ_EKRAN")) {
                    let mut v = format!("P6 {} {} 255\n", image.size[0], image.size[1]).into_bytes();
                    v.extend(image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                    let name = format!("ekran{}.ppm", self.step);
                    std::fs::write(std::path::Path::new(&dir).join(name), v).unwrap();
                }
            }
            let t = self.begin.elapsed();
            let shot = |ctx: &Context| ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            match self.step {
                0 if t > ms(500) => shot(ctx),
                1 if t > ms(1000) => ctx.send_viewport_cmd(ViewportCommand::Close),
                2 if t > ms(1600) => shot(ctx),
                3 if t > ms(2200) => {
                    let mut s = self.app.shared.lock().unwrap();
                    assert!(s.run && s.desk.leaving.is_some());
                    assert_eq!(s.desk.cam.want_off.take(), Some(true));
                    self.log.lock().unwrap().push("off");
                    s.desk.cam.off = true;
                }
                _ => {
                    self.app.update(ctx, frame);
                    ctx.request_repaint_after(ms(30));
                    return;
                }
            }
            self.step += 1;
            self.app.update(ctx, frame);
            ctx.request_repaint_after(ms(30));
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let out = log.clone();
    eframe::run_native(
        "Kadraj test",
        eframe::NativeOptions {
            viewport: ViewportBuilder::default().with_inner_size([1140., 808.]).with_active(false),
            event_loop_builder: Some(Box::new(|b| {
                b.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx);
            (app.cfg.lib.open, app.cfg.lib.shut) = (true, true);
            app.tab = 2;
            let mut s = State {
                run: true,
                speed: app.cfg.speed,
                ..Default::default()
            };
            s.desk.lib = app.cfg.lib.clone();
            (s.desk.cam.alive, s.desk.cam.known) = (true, true);
            app.shared = Arc::new(Mutex::new(s));
            Ok(Box::new(Probe { app, begin: Instant::now(), step: 0, log: out }))
        }),
    )
    .unwrap();
    assert_eq!(*log.lock().unwrap(), ["off", "closed"]);
}
