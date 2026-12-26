//! Step-by-step animated first-run onboarding wizard for Tapo C211.
//! Uses custom Painter vector icons so nothing depends on missing font glyphs,
//! and fits strictly inside the minimum window size without vertical scrolling.
use super::*;
use eframe::egui::*;
use std::f32::consts::{PI, TAU};
use ui::{btn, field, status, text, ALERT, BLACK, CTRL, GREEN, LINE, SUB, SURFACE, TEXT};

pub const STEPS: usize = 5;
const TITLES: [&str; STEPS] = [
    "Kamera & Tapo",
    "Hesap & Erişim",
    "Sabit IP & Gizlilik",
    "Sanal Kamera",
    "Bağlan",
];
const TRANSITION_SEC: f32 = 0.30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Skip,
    Demo,
    Connect,
}

pub struct Form<'a> {
    pub ip: &'a mut String,
    pub user: &'a mut String,
    pub pass: &'a mut String,
    pub cloud: &'a mut String,
    pub stream: &'a mut u8,
    pub error: &'a str,
    pub lens: Option<TextureId>,
}

pub struct Wizard {
    pub active: bool,
    pub step: usize,
    anim_dir: f32,
    anim_start: Instant,
    born: Instant,
    last_tick: Instant,
    smooth_step: f32,
    obs_installed: Option<bool>,
    obs_installer: Option<Option<PathBuf>>,
    reveal_pass: bool,
    reveal_cloud: bool,
    #[cfg(test)]
    last_overflow: f32,
}

impl Default for Wizard {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            active: false,
            step: 0,
            anim_dir: 1.,
            anim_start: now - ms(500),
            born: now,
            last_tick: now,
            smooth_step: 0.,
            obs_installed: None,
            obs_installer: None,
            reveal_pass: false,
            reveal_cloud: false,
            #[cfg(test)]
            last_overflow: 0.,
        }
    }
}

impl Wizard {
    pub fn open(&mut self) {
        let now = Instant::now();
        self.active = true;
        self.step = 0;
        self.smooth_step = 0.;
        self.anim_dir = 1.;
        self.anim_start = now;
        self.last_tick = now;
        self.refresh_obs();
    }

    pub fn goto(&mut self, next: usize) {
        let next = next.min(STEPS - 1);
        if next == self.step {
            return;
        }
        self.anim_dir = if next > self.step { 1. } else { -1. };
        self.step = next;
        self.anim_start = Instant::now();
        if next == 3 {
            self.refresh_obs();
        }
    }

    pub fn refresh_obs(&mut self) {
        self.obs_installed = None;
        self.obs_installer = None;
    }

    fn ensure_obs_checked(&mut self) {
        if self.obs_installed.is_none() {
            let ok = driver::installed();
            self.obs_installed = Some(ok);
            self.obs_installer = Some(if ok { None } else { driver::installer() });
        }
    }

    pub fn show(&mut self, ui: &mut Ui, form: Form<'_>) -> Outcome {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        let t = now.saturating_duration_since(self.born).as_secs_f32();
        let raw_p = (now.saturating_duration_since(self.anim_start).as_secs_f32() / TRANSITION_SEC)
            .clamp(0., 1.);
        let ease = 1. - (1. - raw_p).powi(3);
        let k = 1. - (-14. * dt).exp();
        self.smooth_step += (self.step as f32 - self.smooth_step) * k;
        if (self.step as f32 - self.smooth_step).abs() < 0.002 {
            self.smooth_step = self.step as f32;
        }
        // Keep ambient illustrations and step transitions silky smooth while visible.
        ui.ctx().request_repaint_after(ms(16));

        let mut outcome = Outcome::None;
        let avail = ui.available_size();
        let max_w = avail.x.min(1040.);
        let side = ((avail.x - max_w) / 2.).max(0.);
        let compact = avail.y < 590.;
        let stepper_h = 46.;
        let footer_h = 42.;
        let gap = if compact { 10. } else { 14. };
        let card_h = (avail.y - stepper_h - footer_h - gap * 2. - 6.).max(400.);

        ui.add_space(4.);
        ui.horizontal(|ui| {
            if side > 0. {
                ui.add_space(side);
            }
            ui.vertical(|ui| {
                ui.set_width(max_w);

                // 1. Animated top stepper with custom vector icons for every step
                self.stepper(ui, max_w, stepper_h);
                ui.add_space(gap);

                // 2. Main card — exact height, zero vertical scrollbar
                let (card_rect, _) = ui.allocate_exact_size(vec2(max_w, card_h), Sense::hover());
                let p = ui.painter();
                p.rect(
                    card_rect,
                    16,
                    SURFACE,
                    Stroke::new(1f32, LINE),
                    StrokeKind::Inside,
                );

                let pad = if compact { 16. } else { 22. };
                let inner = card_rect.shrink(pad);
                let header_h = 22.;
                let body_top = inner.top() + header_h + if compact { 8. } else { 12. };
                let body_h = (inner.bottom() - body_top).max(320.);

                // Card top header: pulsing step badge + Skip link
                {
                    let head_rect = Rect::from_min_size(inner.min, vec2(inner.width(), header_h));
                    let mut hui = ui.new_child(
                        UiBuilder::new()
                            .max_rect(head_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    let pulse = 0.65 + 0.35 * (t * 3.5).sin();
                    let (dot_r, _) = hui.allocate_exact_size(vec2(12., 12.), Sense::hover());
                    hui.painter().circle_filled(
                        dot_r.center(),
                        3.5,
                        GREEN.linear_multiply(pulse),
                    );
                    hui.label(
                        text(&format!("ADIM {} / {STEPS}", self.step + 1), 12., GREEN)
                            .monospace()
                            .strong(),
                    );
                    hui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .link(text("Kurulumu atla", 13., SUB))
                            .on_hover_text("Kurulumu zaten yaptıysan doğrudan bağlantı ekranına geç")
                            .clicked()
                        {
                            outcome = Outcome::Skip;
                        }
                    });
                }

                // Split body: Left animated vector hero stage + Right animated content panel
                let stage_w = (inner.width() * 0.32).clamp(245., 315.);
                let col_gap = if compact { 16. } else { 22. };
                let stage_rect = Rect::from_min_size(
                    pos2(inner.left(), body_top),
                    vec2(stage_w, body_h),
                );
                let content_rect = Rect::from_min_size(
                    pos2(stage_rect.right() + col_gap, body_top),
                    vec2(inner.width() - stage_w - col_gap, body_h),
                );

                // Left animated hero stage
                let ip_ok = is_private_ip(form.ip);
                let user_ok = !form.user.trim().is_empty();
                let pass_ok = !form.pass.is_empty();
                self.draw_stage(
                    ui,
                    stage_rect,
                    t,
                    ease,
                    form.lens,
                    (ip_ok, user_ok, pass_ok),
                );

                // Right content column with horizontal slide + fade transition
                let slide_x = self.anim_dir * (1. - ease) * 34.;
                let shifted = content_rect.translate(vec2(slide_x, 0.));
                let mut cui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(shifted)
                        .layout(Layout::top_down(Align::Min)),
                );
                cui.set_clip_rect(content_rect.expand2(vec2(6., 2.)));
                cui.multiply_opacity(ease);

                match self.step {
                    0 => self.step_tapo(&mut cui, compact, raw_p),
                    1 => self.step_account(&mut cui, compact, raw_p),
                    2 => self.step_network(&mut cui, form.ip, compact, raw_p),
                    3 => self.step_obs(&mut cui, compact),
                    _ => self.step_connect(&mut cui, form, compact),
                }
                #[cfg(test)]
                {
                    self.last_overflow = (cui.min_rect().bottom() - content_rect.bottom()).max(0.);
                }

                ui.add_space(gap);

                // 3. Bottom navigation bar with crisp vector arrow icons
                let (foot_rect, _) =
                    ui.allocate_exact_size(vec2(max_w, footer_h), Sense::hover());
                let mut fui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(foot_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );

                if self.step > 0 && nav_btn(&mut fui, "Geri", 118., 38., false, NavIcon::Left) {
                    self.goto(self.step - 1);
                }
                if self.step == 0 || self.step == STEPS - 1 {
                    if self.step > 0 {
                        fui.add_space(8.);
                    }
                    if fui
                        .link(text("Kamerasız dene", 14., SUB))
                        .on_hover_text("Test görüntüsü ve sanal kamera çıkışı ile dene")
                        .clicked()
                    {
                        outcome = Outcome::Demo;
                    }
                }

                // Centered animated step dots
                let dots_c = foot_rect.center();
                let dot_gap = 14.;
                let start_x = dots_c.x - (STEPS as f32 - 1.) * dot_gap / 2.;
                for i in 0..STEPS {
                    let dist = (self.smooth_step - i as f32).abs().clamp(0., 1.);
                    let active_w = 1. - dist;
                    let w = 6. + active_w * 14.;
                    let r = Rect::from_center_size(
                        pos2(start_x + i as f32 * dot_gap, dots_c.y),
                        vec2(w, 6.),
                    );
                    let col = if active_w > 0.3 {
                        GREEN
                    } else if i < self.step {
                        Color32::from_rgb(76, 128, 46)
                    } else {
                        LINE
                    };
                    fui.painter().rect_filled(r, 3, col);
                }

                fui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.step + 1 < STEPS {
                        let (label, w) = if self.step == STEPS - 2 {
                            ("Bağlantıya geç", 172.)
                        } else {
                            ("İleri", 122.)
                        };
                        if nav_btn(ui, label, w, 38., true, NavIcon::Right) {
                            self.goto(self.step + 1);
                        }
                    } else if nav_btn(ui, "Bağlan ve Başla", 184., 38., true, NavIcon::Check) {
                        outcome = Outcome::Connect;
                    }
                });
            });
        });

        outcome
    }

    fn stepper(&mut self, ui: &mut Ui, max_w: f32, h: f32) {
        let (bar, _) = ui.allocate_exact_size(vec2(max_w, h), Sense::hover());
        let p = ui.painter();
        p.rect(bar, 12, SURFACE, Stroke::new(1f32, LINE), StrokeKind::Inside);

        let pad = 4.;
        let inner = bar.shrink(pad);
        let seg_w = inner.width() / STEPS as f32;

        // Gliding animated highlight pill behind the active step
        let pill = Rect::from_min_size(
            pos2(inner.left() + self.smooth_step * seg_w, inner.top()),
            vec2(seg_w, inner.height()),
        );
        p.rect(
            pill,
            9,
            Color32::from_rgb(24, 42, 18),
            Stroke::new(1.2f32, GREEN),
            StrokeKind::Inside,
        );

        // Smooth animated bottom progress bar
        let prog_frac = ((self.smooth_step + 1.) / STEPS as f32).clamp(0., 1.);
        let prog_rect = Rect::from_min_size(
            pos2(bar.left() + 10., bar.bottom() - 2.5),
            vec2((bar.width() - 20.) * prog_frac, 2.),
        );
        p.rect_filled(prog_rect, 1, GREEN.linear_multiply(0.8));

        for (i, title) in TITLES.iter().enumerate() {
            let seg = Rect::from_min_size(
                pos2(inner.left() + i as f32 * seg_w, inner.top()),
                vec2(seg_w, inner.height()),
            );
            let res = ui.interact(seg, ui.id().with(("step_tab", i)), Sense::click());
            let active = i == self.step;
            let done = i < self.step;

            if res.hovered() && !active {
                p.rect_filled(seg, 9, Color32::from_rgba_unmultiplied(255, 255, 255, 10));
            }
            if res.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            let icon_c = pos2(seg.left() + 20., seg.center().y);
            let badge_fill = if done {
                GREEN
            } else if active {
                Color32::from_rgb(38, 66, 26)
            } else {
                CTRL
            };
            p.circle_filled(icon_c, 11.5, badge_fill);
            if active {
                p.circle_stroke(icon_c, 11.5, Stroke::new(1f32, GREEN));
            }

            if done {
                draw_check(p, icon_c, 5.5, BLACK, 2.0);
            } else {
                let icon_col = if active { GREEN } else { SUB };
                draw_step_icon(p, icon_c, i, icon_col);
            }

            let font_size = if seg_w < 170. { 12. } else { 13. };
            let txt_col = if active {
                TEXT
            } else if done {
                Color32::from_rgb(206, 228, 196)
            } else {
                SUB
            };
            p.text(
                pos2(seg.left() + 37., seg.center().y),
                Align2::LEFT_CENTER,
                *title,
                FontId::proportional(font_size),
                txt_col,
            );

            if res.clicked() {
                self.goto(i);
            }
        }
    }

    fn draw_stage(
        &self,
        ui: &Ui,
        rect: Rect,
        t: f32,
        ease: f32,
        lens: Option<TextureId>,
        ready: (bool, bool, bool),
    ) {
        let p = ui.painter().with_clip_rect(rect);
        p.rect(rect, 14, BLACK, Stroke::new(1f32, LINE), StrokeKind::Inside);

        // Subtle animated radial aura
        let c = rect.center() - vec2(0., 16.);
        let breath = 1. + 0.04 * (t * 2.1).sin();
        let base_r = (rect.width().min(rect.height()) * 0.36) * breath * (0.88 + 0.12 * ease);
        for i in (1..=14).rev() {
            let k = i as f32 / 14.;
            let q = (1. - k).powi(2);
            let col = if self.step == 3 && self.obs_installed == Some(false) {
                Color32::from_rgb(
                    7 + (q * 48.) as u8,
                    9 + (q * 24.) as u8,
                    8 + (q * 12.) as u8,
                )
            } else {
                Color32::from_rgb(
                    7 + (q * 20.) as u8,
                    9 + (q * 54.) as u8,
                    8 + (q * 10.) as u8,
                )
            };
            p.circle_filled(c, base_r * (0.5 + k * 0.95), col);
        }

        // Signature Kadraj viewfinder corner brackets
        let corner_pad = 14.;
        let arm = 14.;
        let bracket_col = GREEN.linear_multiply(0.55 + 0.35 * ease);
        for (sx, sy) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
            let corner = pos2(
                if sx < 0. { rect.left() + corner_pad } else { rect.right() - corner_pad },
                if sy < 0. { rect.top() + corner_pad } else { rect.bottom() - corner_pad },
            );
            p.line_segment(
                [corner, corner + vec2(-sx * arm, 0.)],
                Stroke::new(1.5f32, bracket_col),
            );
            p.line_segment(
                [corner, corner + vec2(0., -sy * arm)],
                Stroke::new(1.5f32, bracket_col),
            );
        }

        // Step-specific animated vector illustration
        let caption = match self.step {
            0 => {
                draw_scene_tapo(&p, c, t, ease, lens);
                "Tapo C211  ·  2,4 GHz Wi-Fi"
            }
            1 => {
                draw_scene_account(&p, c, t, ease);
                "RTSP 554  ·  ONVIF 2020"
            }
            2 => {
                draw_scene_network(&p, c, t, ease);
                "Sabit IP  ·  Yerel Gizlilik"
            }
            3 => {
                let ok = self.obs_installed.unwrap_or(false);
                draw_scene_obs(&p, c, t, ease, ok);
                if ok {
                    "OBS Virtual Camera  ·  Hazır"
                } else {
                    "OBS Virtual Camera  ·  İsteğe Bağlı"
                }
            }
            _ => {
                draw_scene_connect(&p, c, t, ease, lens, ready);
                "Yerel Bağlantı  ·  DPAPI Şifreli"
            }
        };

        // Bottom caption inside visual stage
        p.text(
            pos2(rect.center().x, rect.bottom() - 22.),
            Align2::CENTER_CENTER,
            caption,
            FontId::monospace(11.5),
            SUB,
        );
    }

    fn step_tapo(&self, ui: &mut Ui, compact: bool, progress: f32) {
        step_heading(
            ui,
            "Kamerayı hazırla ve Tapo uygulamasına ekle",
            "Kameranı kutusundan çıkarıp telefonundaki TP-Link Tapo uygulamasıyla yerel ağına bağla.",
            compact,
        );

        let items = [
            (
                "1",
                "Kamerayı prize tak",
                "Tapo C211'i adaptörle güce bağla ve ön yüzdeki durum ışığının yanıp sönmesini bekle.",
            ),
            (
                "2",
                "Tapo uygulamasını aç ve giriş yap",
                "Telefonuna TP-Link Tapo uygulamasını yükleyip TP-Link hesabınla oturum aç.",
            ),
            (
                "3",
                "2,4 GHz Wi-Fi ağına bağla",
                "Sağ üstteki + simgesinden Tapo C211'i seç ve 2,4 GHz Wi-Fi ağına ekle. Bilgisayarın da aynı ağda olmalı (mümkünse Ethernet).",
            ),
            (
                "4",
                "İlk kurulumda interneti açık bırak",
                "İlk ekleme için internet gerekir. Yalnızca yerel ağ kısıtlamasını 3. adımda yapacağız.",
            ),
        ];
        for (idx, (num, title, body)) in items.iter().enumerate() {
            stagger_item(ui, num, title, body, compact, progress, idx);
        }

        callout(
            ui,
            GREEN,
            "Kamera yanında değil mi?",
            "Sol alttaki \"Kamerasız dene\" bağlantısıyla test görüntüsü ve sanal kamerayı hemen deneyebilirsin.",
            compact,
        );
    }

    fn step_account(&self, ui: &mut Ui, compact: bool, progress: f32) {
        step_heading(
            ui,
            "Kamera hesabı oluştur ve erişimi aç",
            "Kadraj'ın görüntü alması ve motoru döndürmesi için Tapo uygulamasında şu ayarları aç.",
            compact,
        );

        let items = [
            (
                "1",
                "Yerel kamera hesabı oluştur",
                "Tapo > Kamera Ayarları > Gelişmiş Ayarlar > Kamera Hesabı bölümünde kullanıcı adı ve parola belirle. Bu alan TP-Link bulut şifren değildir.",
            ),
            (
                "2",
                "Third-Party Compatibility ayarını aç",
                "Tapo ana ekranında Ben (Me) > Third-Party Services > Third-Party Compatibility seçeneğini aç (eski sürümlerde Tapo Lab altındadır).",
            ),
            (
                "3",
                "MAC adresini not al (isteğe bağlı)",
                "Cihaz Bilgileri ekranından kameranın MAC adresini not alabilirsin; 3. adımda sadece yerel ağ için modemden internet kısıtlaması yapmak istersen gerekecek.",
            ),
            (
                "4",
                "Kameranın kendi takibini kapat (önerilir)",
                "Kadraj'ın kişi/yüz takibini kullanacaksan Tapo uygulamasındaki hareket takibini kapat ki iki takip çakışmasın.",
            ),
        ];
        for (idx, (num, title, body)) in items.iter().enumerate() {
            stagger_item(ui, num, title, body, compact, progress, idx);
        }
    }

    fn step_network(&self, ui: &mut Ui, ip: &mut String, compact: bool, progress: f32) {
        step_heading(
            ui,
            "Statik IP aç ve yerel gizliliği ayarla",
            "Kameranın adresi değişmesin diye Tapo'dan Statik IP aç; istersen modemden internet erişimini kapat.",
            compact,
        );

        stagger_item(
            ui,
            "1",
            "Tapo uygulamasında Statik IP'yi aç",
            "Cihaz Ayarları > Gelişmiş Ayarlar > Ağ Ayarları yolunu izle, Statik IP seçeneğini aç, ekrandaki IP adresini not al ve sağ üstten Kaydet'e bas.",
            compact,
            progress,
            0,
        );

        Frame::new()
            .fill(BLACK)
            .stroke(Stroke::new(1f32, LINE))
            .corner_radius(10)
            .inner_margin(if compact { 9 } else { 11 })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(Label::new(text("Not aldığın IP:", 13.5, TEXT)).selectable(false));
                    ui.add(
                        TextEdit::singleline(ip)
                            .hint_text(text("192.168.1.120", 13.5, Color32::from_gray(112)))
                            .desired_width(155.)
                            .margin(Margin::symmetric(8, 5)),
                    );
                    let trimmed = ip.trim();
                    if !trimmed.is_empty() {
                        if is_private_ip(trimmed) {
                            let (r, _) = ui.allocate_exact_size(vec2(14., 14.), Sense::hover());
                            draw_check(ui.painter(), r.center(), 5.5, GREEN, 2.0);
                            ui.add(
                                Label::new(text("Son adıma taşınır", 12.5, GREEN))
                                    .selectable(false),
                            );
                        } else {
                            ui.add(
                                Label::new(text("Özel IPv4 gir (192.168.x.x)", 12.5, ALERT))
                                    .selectable(false),
                            );
                        }
                    } else {
                        ui.add(
                            Label::new(text("İsteğe bağlı (son adımda da girilebilir)", 12.5, SUB))
                                .selectable(false),
                        );
                    }
                });
            });

        ui.add_space(if compact { 6. } else { 8. });
        callout(
            ui,
            GREEN,
            "Gizlilik Önerisi — Sadece yerel ağdan görmek istiyorsan (isteğe bağlı)",
            "Modem arayüzünde (Ebeveyn Denetimi / Erişim Kontrolü / MAC Filtreleme) kameranın MAC adresi için yalnızca internet (WAN) erişimini engelle.\n• Yerel ağ (LAN) erişimini açık bırak; port yönlendirme açma.\n• İnternet engellenince telefondan uzaktan izleme durur; Kadraj yerel ağda çalışır ve kamera saatini ONVIF üzerinden kendisi okur.",
            compact,
        );
    }

    fn step_obs(&mut self, ui: &mut Ui, compact: bool) {
        self.ensure_obs_checked();
        let installed = self.obs_installed.unwrap_or(false);
        let installer = self.obs_installer.as_ref().and_then(|o| o.clone());

        step_heading(
            ui,
            "Sanal kamera (OBS Virtual Camera)",
            "Discord, Zoom, Meet veya Escom görüşmelerinde Kadraj'ı webcam olarak kullanmak için sürücü kontrolü.",
            compact,
        );

        Frame::new()
            .fill(BLACK)
            .stroke(Stroke::new(
                1f32,
                if installed {
                    Color32::from_rgb(76, 128, 46)
                } else {
                    Color32::from_rgb(140, 86, 62)
                },
            ))
            .corner_radius(12)
            .inner_margin(if compact { 12 } else { 15 })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if installed {
                    status(ui, "OBS Virtual Camera sürücüsü kurulu ve hazır", true);
                    ui.add_space(6.);
                    ui.add(
                        Label::new(text(
                            "Bağlandıktan sonra Kadraj'da \"Sanal kamerayı başlat\" düğmesine bas (OBS Studio kapalı olmalıdır).",
                            13.5,
                            SUB,
                        ))
                        .selectable(false),
                    );
                    ui.add_space(4.);
                    ui.add(
                        Label::new(text(
                            "Görüşme uygulamasında kamera olarak OBS Virtual Camera'yı, mikrofonu ise ayrıca seç.",
                            13.5,
                            SUB,
                        ))
                        .selectable(false),
                    );
                } else {
                    ui.add(
                        Label::new(
                            text("OBS Virtual Camera sürücüsü bulunamadı", 15., ALERT).strong(),
                        )
                        .selectable(false),
                    );
                    ui.add_space(5.);
                    if let Some(script) = installer {
                        ui.add(
                            Label::new(text(
                                "OBS Studio bulundu ancak sanal kamera sürücüsü kayıtlı değil. Yönetici izniyle tek tıkla kaydedebilirsin.",
                                13.5,
                                SUB,
                            ))
                            .selectable(false),
                        );
                        ui.add_space(8.);
                        ui.horizontal(|ui| {
                            if btn(ui, "OBS sanal kamerayı onar", 205., 34., true).clicked() {
                                driver::run_installer(&script);
                            }
                            if btn(ui, "Tekrar kontrol et", 148., 34., false).clicked() {
                                self.refresh_obs();
                            }
                        });
                    } else {
                        ui.add(
                            Label::new(text(
                                "Sanal kamera için OBS Studio'yu obsproject.com adresinden Windows yükleyicisiyle kur, ardından \"Tekrar kontrol et\" düğmesine bas.",
                                13.5,
                                SUB,
                            ))
                            .selectable(false),
                        );
                        ui.add_space(8.);
                        if btn(ui, "Tekrar kontrol et", 160., 34., false).clicked() {
                            self.refresh_obs();
                        }
                    }
                }
            });

        ui.add_space(if compact { 8. } else { 10. });
        callout(
            ui,
            LINE,
            "İsteğe bağlı adım",
            "OBS olmadan da bir sonraki adıma geçebilir; canlı önizleme, kişi/yüz takibi, fotoğraf ve yerel MKV kayıt özelliklerini kullanabilirsin.",
            compact,
        );
    }

    fn step_connect(&mut self, ui: &mut Ui, form: Form<'_>, compact: bool) {
        step_heading(
            ui,
            "Kameraya bağlan ve başla",
            "Sabit IP adresini ve 2. adımda oluşturduğun kamera hesabı bilgilerini gir.",
            compact,
        );

        let w = ui.available_width();
        let half = (w - 12.) / 2.;

        // Row 1: Static IP + Stream Quality side by side
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(half);
                field(ui, "Sabit IP adresi", form.ip, "192.168.1.120", false);
            });
            ui.add_space(4.);
            ui.vertical(|ui| {
                ui.set_width(half);
                ui.label(text("Görüntü kalitesi", 14., SUB));
                let q = (half - 8.) / 2.;
                ui.horizontal(|ui| {
                    for (i, t) in [(1u8, "Yüksek"), (2u8, "Düşük")] {
                        if btn(ui, t, q, 38., *form.stream == i)
                            .on_hover_text(
                                ["2304 × 1296 (/stream1)", "Yavaş ağ / PC (/stream2)"]
                                    [i as usize - 1],
                            )
                            .clicked()
                        {
                            *form.stream = i;
                        }
                    }
                });
            });
        });

        ui.add_space(if compact { 4. } else { 8. });

        // Row 2: Camera Account + Camera Password side by side
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(half);
                field(ui, "Kamera hesabı", form.user, "Kullanıcı adı", false);
            });
            ui.add_space(4.);
            ui.vertical(|ui| {
                ui.set_width(half);
                field(ui, "Kamera parolası", form.pass, "", !self.reveal_pass);
                ui.checkbox(&mut self.reveal_pass, "Parolayı göster");
            });
        });

        ui.add_space(if compact { 4. } else { 8. });

        // Row 3: Optional TP-Link Cloud Password box
        Frame::new()
            .fill(BLACK)
            .stroke(Stroke::new(1f32, LINE))
            .corner_radius(10)
            .inner_margin(if compact { 10 } else { 12 })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(text("TP-Link hesap şifresi", 14., TEXT).strong());
                    ui.label(text("(İsteğe bağlı)", 12., GREEN).monospace());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.checkbox(&mut self.reveal_cloud, "Göster");
                    });
                });
                ui.add(
                    Label::new(text(
                        "Gece modu ve kamerayı açıp kapatmak için Tapo uygulama şifren (boş bırakılabilir, yerel DPAPI ile şifrelenir).",
                        12.5,
                        SUB,
                    ))
                    .selectable(false),
                );
                ui.add_space(4.);
                ui.add(
                    TextEdit::singleline(form.cloud)
                        .password(!self.reveal_cloud)
                        .hint_text(text("Boş bırakılabilir", 13.5, Color32::from_gray(112)))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 6)),
                );
            });

        ui.add_space(if compact { 6. } else { 8. });
        if !form.error.is_empty() {
            ui.colored_label(ALERT, form.error);
        } else {
            ui.add(
                Label::new(text(
                    "İlk görüntü gelince hesap Windows'ta şifreli kaydedilir ve sonraki açılışlarda otomatik bağlanılır.",
                    12.5,
                    SUB,
                ))
                .selectable(false),
            );
        }
    }
}

pub fn is_private_ip(s: &str) -> bool {
    s.trim()
        .parse::<Ipv4Addr>()
        .ok()
        .is_some_and(|ip| ip.is_private())
}

fn step_heading(ui: &mut Ui, title: &str, sub: &str, compact: bool) {
    ui.add(
        Label::new(text(title, if compact { 20. } else { 22. }, TEXT).strong()).selectable(false),
    );
    ui.add(Label::new(text(sub, 13.5, SUB)).selectable(false));
    ui.add_space(if compact { 8. } else { 12. });
}

fn stagger_item(
    ui: &mut Ui,
    num: &str,
    title: &str,
    body: &str,
    compact: bool,
    progress: f32,
    idx: usize,
) {
    let delay = idx as f32 * 0.09;
    let local = ((progress - delay) / (1. - delay).max(0.2)).clamp(0., 1.);
    let alpha = 1. - (1. - local).powi(2);
    ui.scope(|ui| {
        ui.multiply_opacity(0.35 + 0.65 * alpha);
        Frame::new()
            .fill(BLACK)
            .stroke(Stroke::new(1f32, LINE))
            .corner_radius(10)
            .inner_margin(if compact { 8 } else { 10 })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                    ui.painter().circle_filled(r.center(), 11., CTRL);
                    ui.painter()
                        .circle_stroke(r.center(), 11., Stroke::new(1f32, LINE));
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        num,
                        FontId::proportional(12.5),
                        GREEN,
                    );
                    ui.add_space(3.);
                    ui.vertical(|ui| {
                        ui.add(Label::new(text(title, 14., TEXT).strong()).selectable(false));
                        ui.add(Label::new(text(body, 12.8, SUB)).selectable(false));
                    });
                });
            });
    });
    ui.add_space(if compact { 5. } else { 7. });
}

fn callout(ui: &mut Ui, accent: Color32, title: &str, body: &str, compact: bool) {
    Frame::new()
        .fill(Color32::from_rgb(13, 18, 14))
        .stroke(Stroke::new(1f32, accent))
        .corner_radius(10)
        .inner_margin(if compact { 10 } else { 12 })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                Label::new(text(title, 14., if accent == GREEN { GREEN } else { TEXT }).strong())
                    .selectable(false),
            );
            ui.add_space(2.);
            ui.add(Label::new(text(body, 12.8, SUB)).selectable(false));
        });
}

#[derive(Clone, Copy)]
enum NavIcon {
    Left,
    Right,
    Check,
}

/// Navigation button with a crisp custom-drawn vector arrow or checkmark (no font glyph gaps).
fn nav_btn(ui: &mut Ui, label: &str, w: f32, h: f32, primary: bool, icon: NavIcon) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hot = res.hovered() && ui.is_enabled();
    let p = ui.painter();
    let fg = if primary { BLACK } else { TEXT };
    let bg = if hot {
        if primary {
            Color32::from_rgb(176, 255, 119)
        } else {
            Color32::from_rgb(51, 61, 51)
        }
    } else if primary {
        GREEN
    } else {
        CTRL
    };
    p.rect_filled(r, 8, bg);
    if !primary {
        p.rect_stroke(r, 8, Stroke::new(1f32, LINE), StrokeKind::Inside);
    }
    if res.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(1f32, GREEN), StrokeKind::Inside);
    }

    let nudge = if hot { 2.5 } else { 0. };
    match icon {
        NavIcon::Left => {
            draw_arrow(p, pos2(r.left() + 22. - nudge, r.center().y), -1., 5.5, fg);
            p.text(
                pos2(r.center().x + 8., r.center().y),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(15.),
                fg,
            );
        }
        NavIcon::Right => {
            p.text(
                pos2(r.center().x - 9., r.center().y),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(15.),
                fg,
            );
            draw_arrow(p, pos2(r.right() - 22. + nudge, r.center().y), 1., 5.5, fg);
        }
        NavIcon::Check => {
            draw_check(p, pos2(r.left() + 22., r.center().y), 5.5, fg, 2.2);
            p.text(
                pos2(r.center().x + 9., r.center().y),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(15.),
                fg,
            );
        }
    }
    if hot {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    res.clicked()
}

/// Crisp vector arrow pointing left (`dir = -1.`) or right (`dir = 1.`).
fn draw_arrow(p: &Painter, c: Pos2, dir: f32, size: f32, color: Color32) {
    let s = Stroke::new(1.9f32, color);
    let tip = c + vec2(dir * size, 0.);
    let tail = c - vec2(dir * size, 0.);
    p.line_segment([tail, tip], s);
    p.line_segment([tip, tip + vec2(-dir * size * 0.72, -size * 0.72)], s);
    p.line_segment([tip, tip + vec2(-dir * size * 0.72, size * 0.72)], s);
}

/// Crisp vector checkmark.
fn draw_check(p: &Painter, c: Pos2, size: f32, color: Color32, width: f32) {
    let s = Stroke::new(width, color);
    let a = c + vec2(-size * 0.85, 0.05 * size);
    let b = c + vec2(-size * 0.15, size * 0.72);
    let d = c + vec2(size * 0.95, -size * 0.65);
    p.line_segment([a, b], s);
    p.line_segment([b, d], s);
}

/// Small vector icon inside each stepper tab badge.
fn draw_step_icon(p: &Painter, c: Pos2, step: usize, col: Color32) {
    let s = Stroke::new(1.5f32, col);
    match step {
        // 0: Camera / lens
        0 => {
            let body = Rect::from_center_size(c + vec2(0., 0.5), vec2(12., 8.5));
            p.rect_stroke(body, 2, s, StrokeKind::Middle);
            p.circle_stroke(c + vec2(0., 0.5), 2.3, s);
            p.line_segment([c + vec2(-2.5, -4.5), c + vec2(2.5, -4.5)], s);
        }
        // 1: Key
        1 => {
            p.circle_stroke(c + vec2(-3., 0.), 2.8, s);
            p.line_segment([c + vec2(-0.2, 0.), c + vec2(5.5, 0.)], s);
            p.line_segment([c + vec2(3., 0.), c + vec2(3., 2.6)], s);
            p.line_segment([c + vec2(5.2, 0.), c + vec2(5.2, 2.2)], s);
        }
        // 2: Shield (Static IP & Privacy)
        2 => {
            let pts = [
                c + vec2(0., -5.8),
                c + vec2(4.8, -3.5),
                c + vec2(4.2, 1.8),
                c + vec2(0., 5.8),
                c + vec2(-4.2, 1.8),
                c + vec2(-4.8, -3.5),
            ];
            for w in pts.windows(2) {
                p.line_segment([w[0], w[1]], s);
            }
            p.line_segment([pts[5], pts[0]], s);
        }
        // 3: Monitor / Virtual Camera
        3 => {
            let scr = Rect::from_center_size(c + vec2(0., -1.), vec2(12., 8.));
            p.rect_stroke(scr, 1.5, s, StrokeKind::Middle);
            p.line_segment([c + vec2(0., 3.2), c + vec2(0., 5.2)], s);
            p.line_segment([c + vec2(-3.5, 5.2), c + vec2(3.5, 5.2)], s);
            p.circle_filled(c + vec2(0., -1.), 1.6, col);
        }
        // 4: Connect reticle / plug
        _ => {
            p.circle_stroke(c, 4.8, s);
            p.circle_filled(c, 1.8, col);
            for d in [vec2(1., 0.), vec2(-1., 0.), vec2(0., 1.), vec2(0., -1.)] {
                p.line_segment([c + d * 4.8, c + d * 6.8], s);
            }
        }
    }
}

fn draw_arc(p: &Painter, c: Pos2, r: f32, start: f32, end: f32, stroke: Stroke) {
    const N: usize = 20;
    let pts: Vec<Pos2> = (0..=N)
        .map(|i| {
            let a = start + (end - start) * i as f32 / N as f32;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    for w in pts.windows(2) {
        p.line_segment([w[0], w[1]], stroke);
    }
}

/// Step 1 animated scene: Tapo C211 camera + centered pulsing Wi-Fi waves + smartphone pairing.
fn draw_scene_tapo(p: &Painter, c: Pos2, t: f32, ease: f32, lens: Option<TextureId>) {
    let cam_c = c + vec2(-28., 22.);
    // Camera lens / dome
    if let Some(id) = lens {
        let sz = 78. * (0.9 + 0.1 * ease);
        p.image(
            id,
            Rect::from_center_size(cam_c, Vec2::splat(sz)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        p.circle_filled(cam_c, 34., SURFACE);
        p.circle_stroke(cam_c, 34., Stroke::new(2f32, GREEN));
        p.circle_filled(cam_c, 14., BLACK);
    }
    // Blinking camera pairing LED
    let blink = if ((t * 2.2) as i32) % 2 == 0 { 1. } else { 0.2 };
    p.circle_filled(cam_c + vec2(0., 28.), 3.5, GREEN.linear_multiply(blink));

    // Expanding Wi-Fi arcs centered straight above the camera top
    let wave_c = cam_c + vec2(0., -30.);
    for k in 0..3 {
        let phase = (t * 0.75 + k as f32 / 3.).fract();
        let rad = 14. + phase * 36.;
        let alpha = (1. - phase) * ease;
        draw_arc(
            p,
            wave_c,
            rad,
            -PI * 0.72,
            -PI * 0.28,
            Stroke::new(2.2f32, GREEN.linear_multiply(alpha)),
        );
    }

    // Smartphone silhouette on the right
    let phone_bob = (t * 1.8).sin() * 2.5;
    let phone = Rect::from_center_size(c + vec2(54., 6. + phone_bob), vec2(44., 76.));
    p.rect(phone, 8, SURFACE, Stroke::new(1.6f32, SUB), StrokeKind::Inside);
    let scr = phone.shrink2(vec2(5., 10.));
    p.rect_filled(scr, 4, BLACK);
    // Tapo app mini green badge inside phone screen
    p.circle_filled(scr.center() + vec2(0., -6.), 8., Color32::from_rgb(26, 48, 20));
    p.circle_stroke(scr.center() + vec2(0., -6.), 8., Stroke::new(1.3f32, GREEN));
    draw_check(p, scr.center() + vec2(0., -6.), 4., GREEN, 1.6);
    p.text(
        scr.center() + vec2(0., 12.),
        Align2::CENTER_CENTER,
        "Tapo",
        FontId::proportional(10.),
        TEXT,
    );
}

/// Step 2 animated scene: Orbiting authorization dial + shield/key + RTSP/ONVIF port badges.
fn draw_scene_account(p: &Painter, c: Pos2, t: f32, ease: f32) {
    let center = c + vec2(0., -10.);
    // Gently rotating dashed ring
    for i in 0..24 {
        let a = t * 0.45 + TAU * i as f32 / 24.;
        let d = vec2(a.cos(), a.sin());
        let col = if i % 6 == 0 { GREEN } else { LINE };
        p.line_segment([center + d * 48., center + d * 56.], Stroke::new(1.8f32, col));
    }

    // Glowing shield
    let s = 34. * (0.9 + 0.1 * ease);
    let pts = [
        center + vec2(0., -s),
        center + vec2(s * 0.82, -s * 0.58),
        center + vec2(s * 0.72, s * 0.34),
        center + vec2(0., s),
        center + vec2(-s * 0.72, s * 0.34),
        center + vec2(-s * 0.82, -s * 0.58),
    ];
    p.add(epaint::PathShape::convex_polygon(
        pts.to_vec(),
        Color32::from_rgb(18, 30, 16),
        Stroke::new(2f32, GREEN),
    ));

    // Key inside shield
    let ks = Stroke::new(2.2f32, TEXT);
    p.circle_stroke(center + vec2(-8., 0.), 6.5, ks);
    p.line_segment([center + vec2(-1.5, 0.), center + vec2(14., 0.)], ks);
    p.line_segment([center + vec2(7., 0.), center + vec2(7., 6.)], ks);
    p.line_segment([center + vec2(12., 0.), center + vec2(12., 4.5)], ks);

    // Live port badges below
    for (idx, (label, dx)) in [("RTSP 554", -50.), ("ONVIF 2020", 50.)].iter().enumerate() {
        let pill = Rect::from_center_size(c + vec2(*dx, 68.), vec2(88., 24.));
        p.rect(pill, 6, SURFACE, Stroke::new(1f32, LINE), StrokeKind::Inside);
        let pulse = 0.45 + 0.55 * ((t * 2.6 + idx as f32 * PI).sin() * 0.5 + 0.5);
        p.circle_filled(pill.left_center() + vec2(11., 0.), 3., GREEN.linear_multiply(pulse));
        p.text(
            pill.center() + vec2(5., 0.),
            Align2::CENTER_CENTER,
            *label,
            FontId::monospace(10.5),
            TEXT,
        );
    }
}

/// Step 3 animated scene: Local LAN topology (Camera <-> Modem <-> PC) + blocked WAN/Cloud shield.
fn draw_scene_network(p: &Painter, c: Pos2, t: f32, ease: f32) {
    let wan = c + vec2(0., -64.);
    let router = c + vec2(0., 8.);
    let cam = c + vec2(-72., 64.);
    let pc = c + vec2(72., 64.);

    // LAN links (Camera <-> Router <-> PC)
    p.line_segment([cam, router], Stroke::new(2f32, Color32::from_rgb(65, 110, 42)));
    p.line_segment([router, pc], Stroke::new(2f32, Color32::from_rgb(65, 110, 42)));

    // Animated green LAN packets traveling between Camera, Router, and PC
    let f1 = (t * 0.65).fract();
    let pkt1 = cam.lerp(router, f1);
    let pkt2 = router.lerp(pc, f1);
    let pkt3 = pc.lerp(router, (t * 0.65 + 0.5).fract());
    for pkt in [pkt1, pkt2, pkt3] {
        p.circle_filled(pkt, 4., GREEN.linear_multiply(ease));
    }

    // Blocked WAN link (Router -> Internet) with pulsing MAC block badge
    let mid_wan = router.lerp(wan, 0.5);
    p.line_segment([router, mid_wan], Stroke::new(1.5f32, LINE));
    p.line_segment(
        [mid_wan, wan],
        Stroke::new(1.5f32, Color32::from_rgb(80, 50, 44)),
    );
    let block_pulse = 0.7 + 0.3 * (t * 3.0).sin();
    p.circle_filled(mid_wan, 12., Color32::from_rgb(44, 22, 18));
    p.circle_stroke(mid_wan, 12., Stroke::new(1.8f32, ALERT.linear_multiply(block_pulse)));
    p.line_segment(
        [mid_wan + vec2(-4.5, -4.5), mid_wan + vec2(4.5, 4.5)],
        Stroke::new(2f32, ALERT),
    );
    p.line_segment(
        [mid_wan + vec2(4.5, -4.5), mid_wan + vec2(-4.5, 4.5)],
        Stroke::new(2f32, ALERT),
    );

    // WAN Globe node
    p.circle_filled(wan, 16., SURFACE);
    p.circle_stroke(wan, 16., Stroke::new(1.3f32, SUB));
    p.line_segment([wan + vec2(-14., 0.), wan + vec2(14., 0.)], Stroke::new(1f32, LINE));
    p.text(
        wan + vec2(24., 0.),
        Align2::LEFT_CENTER,
        "WAN",
        FontId::monospace(10.5),
        ALERT,
    );

    // Router box
    let rbox = Rect::from_center_size(router, vec2(62., 28.));
    p.rect(rbox, 6, SURFACE, Stroke::new(1.6f32, GREEN), StrokeKind::Inside);
    for i in 0..3 {
        let on = ((t * 3. + i as f32) as i32) % 2 == 0;
        p.circle_filled(
            pos2(rbox.left() + 14. + i as f32 * 10., rbox.center().y),
            2.5,
            if on { GREEN } else { LINE },
        );
    }
    p.text(
        pos2(rbox.right() - 14., rbox.center().y),
        Align2::CENTER_CENTER,
        "IP",
        FontId::monospace(10.),
        TEXT,
    );

    // Camera & PC nodes
    for (pt, label, step_icon) in [(cam, "Kamera", 0usize), (pc, "Kadraj", 3usize)] {
        p.circle_filled(pt, 18., SURFACE);
        p.circle_stroke(pt, 18., Stroke::new(1.5f32, GREEN));
        draw_step_icon(p, pt, step_icon, GREEN);
        p.text(
            pt + vec2(0., 28.),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(11.),
            SUB,
        );
    }
}

/// Step 4 animated scene: Kadraj frame streaming into OBS Virtual Camera monitor.
fn draw_scene_obs(p: &Painter, c: Pos2, t: f32, ease: f32, ready: bool) {
    let accent = if ready { GREEN } else { ALERT };
    let mon = Rect::from_center_size(c + vec2(0., -10.), vec2(140., 92.));
    p.rect(mon, 10, SURFACE, Stroke::new(1.8f32, accent), StrokeKind::Inside);
    let scr = mon.shrink(8.);
    p.rect_filled(scr, 6, BLACK);

    // Monitor stand
    p.line_segment([mon.center_bottom(), mon.center_bottom() + vec2(0., 16.)], Stroke::new(3f32, SUB));
    p.line_segment(
        [mon.center_bottom() + vec2(-28., 16.), mon.center_bottom() + vec2(28., 16.)],
        Stroke::new(3f32, SUB),
    );

    // Inside monitor: animated live badge + streaming waveform bars
    let pulse = 0.5 + 0.5 * (t * 3.5).sin();
    p.circle_filled(scr.left_top() + vec2(12., 12.), 3.5, accent.linear_multiply(0.5 + 0.5 * pulse));
    p.text(
        scr.left_top() + vec2(22., 12.),
        Align2::LEFT_CENTER,
        if ready { "CANLI" } else { "OBS" },
        FontId::monospace(10.),
        accent,
    );

    if ready {
        // Animated viewfinder center + check badge
        let badge = scr.center() + vec2(0., 6.);
        p.circle_filled(badge, 18. * (0.9 + 0.1 * ease), Color32::from_rgb(24, 44, 18));
        p.circle_stroke(badge, 18., Stroke::new(1.8f32, GREEN));
        draw_check(p, badge, 8., GREEN, 2.4);
    } else {
        // Animated pulse ring indicating setup needed
        let badge = scr.center() + vec2(0., 6.);
        let r = 16. + (t * 1.4).fract() * 14.;
        p.circle_stroke(
            badge,
            r,
            Stroke::new(1.4f32, ALERT.linear_multiply(1. - (t * 1.4).fract())),
        );
        p.circle_filled(badge, 16., Color32::from_rgb(44, 24, 18));
        p.circle_stroke(badge, 16., Stroke::new(1.6f32, ALERT));
        p.text(badge, Align2::CENTER_CENTER, "!", FontId::proportional(18.), ALERT);
    }

    // Animated signal dots flowing below monitor
    for k in 0..5 {
        let a = ((t * 2.5 - k as f32 * 0.25).sin() * 0.5 + 0.5).clamp(0.2, 1.);
        p.circle_filled(
            c + vec2(-24. + k as f32 * 12., 68.),
            2.6,
            accent.linear_multiply(a),
        );
    }
}

/// Step 5 animated scene: Rotating optical dial + live form readiness badges (IP, Hesap, Parola).
fn draw_scene_connect(
    p: &Painter,
    c: Pos2,
    t: f32,
    ease: f32,
    lens: Option<TextureId>,
    (ip_ok, user_ok, pass_ok): (bool, bool, bool),
) {
    let dial_c = c + vec2(0., -16.);
    let radius = 58. * (0.92 + 0.08 * ease);
    let all_ready = ip_ok && user_ok && pass_ok;

    // Rotating optical tick dial (inspired by Kadraj's setup artwork)
    for i in 0..48 {
        let a = t * if all_ready { 0.55 } else { 0.2 } + TAU * i as f32 / 48.;
        let d = vec2(a.cos(), a.sin());
        let major = i % 6 == 0;
        let col = if i % 12 == 0 {
            GREEN
        } else if major {
            SUB
        } else {
            LINE
        };
        p.line_segment(
            [dial_c + d * (radius - if major { 8. } else { 4. }), dial_c + d * radius],
            Stroke::new(if major { 1.8f32 } else { 1f32 }, col),
        );
    }

    if let Some(id) = lens {
        p.image(
            id,
            Rect::from_center_size(dial_c, Vec2::splat(radius * 1.45)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        p.circle_stroke(dial_c, radius * 0.65, Stroke::new(2f32, GREEN));
    }

    // Live readiness indicators for IP, Hesap, Parola
    for (idx, (label, ok)) in [("IP", ip_ok), ("Hesap", user_ok), ("Parola", pass_ok)]
        .iter()
        .enumerate()
    {
        let dx = (idx as f32 - 1.) * 74.;
        let pill = Rect::from_center_size(c + vec2(dx, 68.), vec2(66., 24.));
        p.rect(
            pill,
            6,
            if *ok { Color32::from_rgb(24, 42, 18) } else { SURFACE },
            Stroke::new(1f32, if *ok { GREEN } else { LINE }),
            StrokeKind::Inside,
        );
        let ic = pill.left_center() + vec2(11., 0.);
        if *ok {
            draw_check(p, ic, 4.2, GREEN, 1.8);
        } else {
            p.circle_stroke(ic, 3.5, Stroke::new(1.2f32, SUB));
        }
        p.text(
            pill.center() + vec2(6., 0.),
            Align2::CENTER_CENTER,
            *label,
            FontId::proportional(11.5),
            if *ok { TEXT } else { SUB },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ip_validation() {
        for ok in ["192.168.1.120", " 10.0.0.15 ", "172.16.4.2"] {
            assert!(is_private_ip(ok), "{ok}");
        }
        for bad in ["", "8.8.8.8", "127.0.0.1", "192.168.1.999", "kamera"] {
            assert!(!is_private_ip(bad), "{bad}");
        }
    }

    #[test]
    fn wizard_fits_minimum_window_without_overflow() {
        let ctx = Context::default();
        let mut wiz = Wizard::default();
        wiz.open();
        let mut ip = String::from("192.168.1.120");
        let mut user = String::from("kamera");
        let mut pass = String::from("parola");
        let mut cloud = String::new();
        let mut stream = 1u8;
        let min_win = vec2(960., 680.);
        for step in 0..STEPS {
            wiz.goto(step);
            let mut used = Rect::NOTHING;
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, min_win)),
                ..Default::default()
            };
            let out = ctx.run(raw, |cx| {
                CentralPanel::default()
                    .frame(Frame::new().fill(BLACK).inner_margin(Margin::symmetric(26, 19)))
                    .show(cx, |ui| {
                        // Reserve header height matching App::update
                        ui.allocate_space(vec2(ui.available_width(), 52.));
                        let res = wiz.show(
                            ui,
                            Form {
                                ip: &mut ip,
                                user: &mut user,
                                pass: &mut pass,
                                cloud: &mut cloud,
                                stream: &mut stream,
                                error: "",
                                lens: None,
                            },
                        );
                        assert_eq!(res, Outcome::None);
                        used = ui.min_rect();
                    });
            });
            assert!(!out.shapes.is_empty(), "step {step}");
            assert!(
                wiz.last_overflow <= 0.5,
                "step {step} content clipped inside card by {} px at {min_win:?}",
                wiz.last_overflow
            );
            assert!(
                used.bottom() <= min_win.y + 1.,
                "step {step} overflowed vertically: {} > {}",
                used.bottom(),
                min_win.y
            );
            assert!(
                used.right() <= min_win.x + 1.,
                "step {step} overflowed horizontally: {} > {}",
                used.right(),
                min_win.x
            );
        }
    }
}
