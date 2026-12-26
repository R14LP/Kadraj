use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
pub const N: usize = 26;
pub const LABELS: [&str; N] = [
    "Sol",
    "Sağ",
    "Yukarı",
    "Aşağı",
    "Yakınlaştır",
    "Uzaklaştır",
    "1×",
    "2×",
    "5×",
    "10×",
    "Preset 1",
    "Preset 2",
    "Preset 3",
    "Preset 4",
    "Preset 5",
    "Preset 6",
    "Sonraki",
    "Geri al",
    "Siyah ekran",
    "Dondur",
    "Fotoğraf",
    "Video kayıt",
    "Ortala",
    "Aynala",
    "Bekleme konumu",
    "Önizleme aç/kapa",
];
pub const PRESETS: [f32; 4] = [1., 2., 5., 10.];
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bind {
    pub key: u8,
    pub mods: u8,
}
pub fn defaults() -> [Bind; N] {
    let mut initial = [0; N];
    initial[..7].copy_from_slice(&[37, 39, 38, 40, 33, 34, 36]);
    initial.map(|key| Bind {
        key,
        mods: if key == 0 { 0 } else { 3 },
    })
}
fn down(k: u8) -> bool {
    unsafe { GetAsyncKeyState(k as i32) < 0 }
}
fn mods() -> u8 {
    down(17) as u8 + 2 * down(18) as u8 + 4 * down(16) as u8 + 8 * (down(91) || down(92)) as u8
}
fn name(k: u8) -> String {
    match k {
        4 => "Orta tuş",
        5 => "Fare 4",
        6 => "Fare 5",
        8 => "Backspace",
        9 => "Tab",
        13 => "Enter",
        19 => "Pause",
        20 => "Caps Lock",
        32 => "Boşluk",
        33 => "PgUp",
        34 => "PgDn",
        35 => "End",
        36 => "Home",
        37 => "Sol",
        38 => "Yukarı",
        39 => "Sağ",
        40 => "Aşağı",
        45 => "Ins",
        46 => "Del",
        48..=57 | 65..=90 => return (k as char).to_string(),
        96..=105 => return format!("Num {}", k - 96),
        106 => "Num *",
        107 => "Num +",
        109 => "Num -",
        110 => "Num .",
        111 => "Num /",
        112..=135 => return format!("F{}", k - 111),
        186..=192 | 219..=223 | 226 => {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
            let c = unsafe { MapVirtualKeyW(k as u32, MAPVK_VK_TO_CHAR) } & 0xffff;
            return char::from_u32(c)
                .filter(|v| !v.is_control())
                .map_or(format!("Tuş {k}"), |v| v.to_string());
        }
        _ => "Atanmadı",
    }
    .into()
}
impl Bind {
    pub fn label(self) -> String {
        let mut t = String::new();
        for (i, m) in ["Ctrl", "Alt", "Shift", "Win"].iter().enumerate() {
            if self.mods & (1 << i) != 0 {
                t.push_str(m);
                t.push_str(" + ");
            }
        }
        t + &name(self.key)
    }
    pub fn event(ctx: &egui::Context) -> Option<Self> {
        use egui::{Event, Key::*};
        ctx.input(|i| {
            i.events.iter().find_map(|event| {
                let Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers: m,
                    ..
                } = event
                else {
                    return None;
                };
                let code = match key {
                    ArrowLeft => 37,
                    ArrowRight => 39,
                    ArrowUp => 38,
                    ArrowDown => 40,
                    PageUp => 33,
                    PageDown => 34,
                    Home => 36,
                    End => 35,
                    Space => 32,
                    Backspace => 8,
                    Tab => 9,
                    Enter => 13,
                    Insert => 45,
                    Delete => 46,
                    other => {
                        let name = other.name();
                        if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
                            name.as_bytes()[0].to_ascii_uppercase()
                        } else {
                            let n = name.strip_prefix('F')?.parse::<u8>().ok()?;
                            if !(1..=24).contains(&n) {
                                return None;
                            }
                            111 + n
                        }
                    }
                };
                Some(Self {
                    key: code,
                    mods: m.ctrl as u8 + 2 * m.alt as u8 + 4 * m.shift as u8 + (mods() & 8),
                })
            })
        })
    }
    pub fn capture() -> Option<Self> {
        let key=(4u8..=226).find(|&k|matches!(k,4..=6|8|9|13|19|20|32..=40|45|46|48..=57|65..=90|96..=107|109..=135|186..=192|219..=223|226)&&down(k))?;
        Some(Self { key, mods: mods() })
    }
}
#[derive(Default)]
pub struct Controls {
    pub binds: [Bind; N],
    pub paused: bool,
    pub recent: Option<(usize, Instant)>,
}
pub const ARROWS: [Point; 4] = [(-0.5, 0.), (0.5, 0.), (0., 0.5), (0., -0.5)];
pub fn act(s: &mut State, i: usize) {
    if s.desk.leaving.is_some() || (s.desk.privacy && !matches!(i, 18 | 21 | 25)) {
        return;
    }
    if i < 10 {
        s.manual();
    }
    if i < 4 && s.desk.frozen.is_some() {
        return;
    }
    match i {
        0..=3 => {
            s.mode = 0;
            s.target = None;
            s.command = Some(ARROWS[i]);
        }
        4 => s.zoom = (s.zoom + 0.25).min(10.),
        5 => s.zoom = (s.zoom - 0.25).max(1.),
        6..=9 => s.zoom = PRESETS[i - 6],
        10..=15 => s.recall(i - 10),
        16 => s.next_shot(),
        17 => s.undo_shot(),
        18 => s.privacy(),
        19 => s.freeze(),
        20 => s.capture(),
        21 => s.toggle_record(),
        22 => {
            s.stop_follow();
            s.manual();
            s.pan = (0.5, 0.5);
        }
        23 => {
            s.desk.lib.look.mirror = !s.desk.lib.look.mirror;
            s.manual();
        }
        24 => s.go_home(),
        25 => s.desk.preview_off = !s.desk.preview_off,
        _ => {}
    }
}
pub fn shortcuts(sh: Shared, keys: Arc<Mutex<Controls>>, demo: bool) {
    thread::spawn(move || {
        let mut last = None;
        let mut t = Instant::now();
        loop {
            thread::sleep(ms(9));
            let mut s = sh.lock().unwrap();
            if !s.run {
                return;
            }
            let mut keys = keys.lock().unwrap();
            let hit = if !keys.paused && s.frame.is_some() {
                let m = mods();
                keys.binds
                    .iter()
                    .position(|b| b.key != 0 && b.mods == m && down(b.key))
            } else {
                None
            };
            if let Some(i) = hit.filter(|&i| i < 4 && !demo) {
                s.hold = Some((ARROWS[i], Instant::now()));
            }
            if let Some(i) = hit {
                if (!demo || i >= 4)
                    && (last != hit || ((4..6).contains(&i) && t.elapsed() > ms(115)))
                {
                    if !keys
                        .recent
                        .is_some_and(|(j, t)| j == i && t.elapsed() < ms(65))
                    {
                        act(&mut s, i);
                        keys.recent = Some((i, Instant::now()));
                    }
                    t = Instant::now();
                }
            }
            last = hit;
        }
    });
}
