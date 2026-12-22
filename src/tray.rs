//! The icon next to the clock. It has its own thread and window, because the main window does not
//! draw or react while it is hidden.
use super::*;
use std::{
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
        OnceLock,
    },
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{Shell::*, WindowsAndMessaging::*},
};
/// The connection that the menu controls. Every new connection replaces it.
struct Link {
    shared: Shared,
    ctx: egui::Context,
}
static LINK: OnceLock<Mutex<Link>> = OnceLock::new();
/// The main window and the icon's own window.
static MAIN: AtomicIsize = AtomicIsize::new(0);
static ICON: AtomicIsize = AtomicIsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);
static HIDDEN: AtomicBool = AtomicBool::new(false);
const CLASS: &str = "KadrajTepsi";
const CLICK: u32 = WM_APP + 1;
/// Sent by a second start of the app.
const OPEN: u32 = WM_APP + 2;
const TELL: u32 = WM_APP + 3;
fn wide(t: &str) -> Vec<u16> {
    t.encode_utf16().chain([0]).collect()
}
fn put(to: &mut [u16], t: &str) {
    let n = to.len() - 1;
    for (a, b) in to[..n].iter_mut().zip(t.encode_utf16()) {
        *a = b;
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Show,
    Spot(usize),
    Preset(usize),
    Night(u8),
    Power(bool),
    Quit,
}
#[derive(Debug, PartialEq)]
pub enum Item {
    /// Text, action, enabled, checked.
    Act(String, Act, bool, bool),
    Sub(String, Vec<Item>),
    Note(String),
    Line,
}
/// What the camera does, in a few words.
pub fn state(s: &State) -> String {
    if let Some(t) = &s.desk.leaving {
        return t.clone();
    }
    match () {
        _ if !s.run => "Bağlı değil",
        _ if s.desk.cam.off => "Kamera kapalı",
        _ if s.lost => "Yeniden bağlanıyor",
        _ if s.frame.is_none() => "Bağlanıyor",
        _ if s.desk.privacy => "Siyah ekran",
        _ if s.desk.frozen.is_some() => "Görüntü donuk",
        _ => "Canlı",
    }
    .into()
}
pub fn menu(s: &State) -> Vec<Item> {
    let act = |t: &str, a, on| Item::Act(t.into(), a, on, false);
    let mut v = vec![act("Kadraj'ı aç", Act::Show, true), Item::Note(state(s)), Item::Line];
    if !s.run {
        v.push(act("Çık", Act::Quit, true));
        return v;
    }
    let (cam, lib) = (&s.desk.cam, &s.desk.lib);
    let free = s.desk.leaving.is_none();
    let on = free && !cam.off && s.frame.is_some();
    let mut list: Vec<_> = lib
        .spots
        .iter()
        .enumerate()
        .map(|(i, p)| act(&p.name, Act::Spot(i), on && s.precise && !s.desk.privacy))
        .collect();
    if list.is_empty() {
        list.push(Item::Note("Kayıtlı konum yok".into()));
    }
    v.push(Item::Sub("Konumlar".into(), list));
    let mut list: Vec<_> = (0..6)
        .filter(|&i| lib.slots[i].shot.is_some())
        .map(|i| {
            let t = lib.slots[i].label(i);
            Item::Act(t, Act::Preset(i), on, s.desk.active == Some(i))
        })
        .collect();
    if list.is_empty() {
        list.push(Item::Note("Kayıtlı preset yok".into()));
    }
    v.push(Item::Sub("Presetler".into(), list));
    let ready = cam.known && free;
    let night = cam.want_night.or(cam.night);
    let list = ["Otomatik", "Açık", "Kapalı"]
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let i = i as u8;
            Item::Act((*t).into(), Act::Night(i), ready && night.is_some(), night == Some(i))
        })
        .collect();
    v.push(Item::Sub("Gece modu".into(), list));
    v.push(Item::Line);
    let off = cam.want_off.unwrap_or(cam.off);
    v.push(act(if off { "Kamerayı aç" } else { "Kamerayı kapat" }, Act::Power(off), ready));
    v.push(act("Bağlantıyı kes ve çık", Act::Quit, !s.desk.ending));
    v
}
/// Does what was chosen. True if the app can end now.
pub fn choose(sh: &Shared, ctx: &egui::Context, a: Act) -> bool {
    let mut s = sh.lock().unwrap();
    match a {
        Act::Show => {}
        Act::Spot(i) => {
            if let Some(at) = s.desk.lib.spots.get(i).map(|p| p.at) {
                s.desk.frozen = None;
                s.visit(at);
            }
        }
        Act::Preset(i) => s.recall(i),
        Act::Night(i) => s.desk.cam.want_night = Some(i),
        Act::Power(true) => s.desk.cam.want_off = Some(false),
        Act::Power(false) => {
            drop(s);
            leave::start(sh.clone(), ctx.clone(), false);
        }
        Act::Quit => {
            if !s.run {
                return true;
            }
            drop(s);
            leave::start(sh.clone(), ctx.clone(), true);
        }
    }
    false
}
fn link<T>(f: impl FnOnce(&Link) -> T) -> Option<T> {
    LINK.get().map(|l| f(&l.lock().unwrap()))
}
/// True while only the icon is left.
pub fn hidden() -> bool {
    HIDDEN.load(Relaxed)
}
/// Asks for a new frame. Windows never paints a hidden window, and the event loop would then wait
/// for it with a full processor core.
pub fn redraw(ctx: &egui::Context) {
    if !hidden() {
        ctx.request_repaint();
    }
}
pub fn show() {
    let h = MAIN.load(Relaxed) as HWND;
    if h.is_null() {
        return;
    }
    HIDDEN.store(false, Relaxed);
    unsafe {
        ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(h);
    }
    link(|l| l.ctx.request_repaint());
}
/// Hides the main window. False if there is no icon that could bring it back.
pub fn hide() -> bool {
    let h = MAIN.load(Relaxed) as HWND;
    if h.is_null() || !READY.load(Relaxed) {
        return false;
    }
    HIDDEN.store(true, Relaxed);
    unsafe { ShowWindow(h, SW_HIDE) };
    true
}
/// Shows a short message next to the clock.
pub fn tell(text: &'static str) {
    let t = Box::into_raw(Box::new(text)) as LPARAM;
    unsafe { PostMessageW(ICON.load(Relaxed) as HWND, TELL, 0, t) };
}
/// A second start only opens the window of the first one. False if this is the first.
pub fn second() -> bool {
    unsafe {
        // Never closed: Windows removes it with the process.
        CreateMutexW(ptr::null(), 0, wide("Local\\KadrajTapoC211").as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        for _ in 0..20 {
            let h = FindWindowW(wide(CLASS).as_ptr(), ptr::null());
            if !h.is_null() {
                AllowSetForegroundWindow(ASFW_ANY);
                PostMessageW(h, OPEN, 0, 0);
                return true;
            }
            thread::sleep(ms(100));
        }
    }
    false
}
pub fn attach(shared: Shared, ctx: egui::Context) {
    let new = Link { shared, ctx };
    if let Err(new) = LINK.set(Mutex::new(new)) {
        *LINK.get().unwrap().lock().unwrap() = new.into_inner().unwrap();
    }
}
pub fn start(main: isize) {
    MAIN.store(main, Relaxed);
    thread::spawn(|| unsafe {
        let class = wide(CLASS);
        let mut c: WNDCLASSW = std::mem::zeroed();
        c.lpfnWndProc = Some(event);
        c.hInstance = GetModuleHandleW(ptr::null());
        c.lpszClassName = class.as_ptr();
        RegisterClassW(&c);
        let none = ptr::null_mut();
        // A normal hidden window, because message-only windows miss the restart of the taskbar.
        let h = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, none, none, c.hInstance, ptr::null());
        if h.is_null() {
            return;
        }
        ICON.store(h as isize, Relaxed);
        icon(h, NIM_ADD, None);
        SetTimer(h, 1, 300, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
}
unsafe fn icon(h: HWND, order: NOTIFY_ICON_MESSAGE, note: Option<&str>) {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = h;
    d.uID = 1;
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = CLICK;
    let (x, y) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
    let own = GetModuleHandleW(ptr::null());
    // Resource 1 is the icon of the exe. Without it Windows has a plain one.
    d.hIcon = LoadImageW(own, 1 as _, IMAGE_ICON, x, y, LR_SHARED);
    if d.hIcon.is_null() {
        d.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
    }
    let tip = link(|l| state(&l.shared.lock().unwrap())).unwrap_or_default();
    put(&mut d.szTip, &format!("Kadraj  ·  {tip}"));
    if let Some(t) = note {
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_NONE;
        put(&mut d.szInfoTitle, "Kadraj");
        put(&mut d.szInfo, t);
    }
    let ok = Shell_NotifyIconW(order, &d) != 0;
    if order == NIM_ADD {
        READY.store(ok, Relaxed);
    }
}
/// Builds a Windows menu. The number of an entry is its place in `acts` plus one.
unsafe fn build(items: &[Item], acts: &mut Vec<Act>) -> HMENU {
    let m = CreatePopupMenu();
    for i in items {
        match i {
            Item::Act(t, a, on, check) => {
                acts.push(*a);
                let mut f = MF_STRING;
                f |= if *on { 0 } else { MF_GRAYED };
                f |= if *check { MF_CHECKED } else { 0 };
                // "&" would underline the next letter.
                AppendMenuW(m, f, acts.len(), wide(&t.replace('&', "&&")).as_ptr());
                if *a == Act::Show {
                    SetMenuDefaultItem(m, acts.len() as u32, 0);
                }
            }
            Item::Sub(t, list) => {
                let sub = build(list, acts);
                AppendMenuW(m, MF_POPUP, sub as usize, wide(t).as_ptr());
            }
            Item::Note(t) => {
                AppendMenuW(m, MF_STRING | MF_GRAYED, 0, wide(t).as_ptr());
            }
            Item::Line => {
                AppendMenuW(m, MF_SEPARATOR, 0, ptr::null());
            }
        }
    }
    m
}
/// Lets a recording and the camera threads finish, then ends the process.
unsafe fn finish(h: HWND, sh: &Shared) -> ! {
    KillTimer(h, 1);
    sh.lock().unwrap().run = false;
    for _ in 0..240 {
        let s = sh.lock().unwrap();
        if s.desk.started.is_none() && !s.desk.motor_live && !s.desk.video_live {
            break;
        }
        drop(s);
        thread::sleep(ms(25));
    }
    icon(h, NIM_DELETE, None);
    std::process::exit(0)
}
unsafe extern "system" fn event(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    static TASKBAR: OnceLock<u32> = OnceLock::new();
    let restarted = *TASKBAR.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
    let now = || link(|l| (l.shared.clone(), l.ctx.clone()));
    match m {
        CLICK if matches!(l as u32, WM_LBUTTONUP | WM_LBUTTONDBLCLK) => show(),
        CLICK if l as u32 == WM_RBUTTONUP => {
            let Some((sh, ctx)) = now() else { return 0 };
            let items = menu(&sh.lock().unwrap());
            let mut acts = Vec::new();
            let menu = build(&items, &mut acts);
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            // Without the focus the menu would stay open after a click elsewhere.
            SetForegroundWindow(h);
            let i = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, 0, h, ptr::null());
            PostMessageW(h, WM_NULL, 0, 0);
            DestroyMenu(menu);
            let Some(&a) = (i as usize).checked_sub(1).and_then(|i| acts.get(i)) else {
                return 0;
            };
            match a {
                Act::Show => show(),
                Act::Quit => {
                    hide();
                    if choose(&sh, &ctx, a) {
                        finish(h, &sh);
                    }
                }
                _ => {
                    choose(&sh, &ctx, a);
                    redraw(&ctx);
                }
            }
        }
        OPEN => show(),
        TELL => icon(h, NIM_MODIFY, Some(*Box::from_raw(l as *mut &'static str))),
        WM_TIMER => {
            if hidden() {
                // Ends the waiting for a frame that was still due, and lets the window save.
                PostMessageW(MAIN.load(Relaxed) as HWND, WM_PAINT, 0, 0);
            }
            static LAST: Mutex<String> = Mutex::new(String::new());
            static KNOWN: AtomicBool = AtomicBool::new(false);
            let Some((sh, _)) = now() else { return 0 };
            let (text, run, ending, failed) = {
                let s = sh.lock().unwrap();
                (state(&s), s.run, s.desk.ending, s.desk.failed)
            };
            if ending && !run {
                if !failed {
                    finish(h, &sh);
                }
                sh.lock().unwrap().desk.ending = false;
                show();
                icon(h, NIM_MODIFY, Some("Kamera kapatılamadı, hâlâ açık."));
            } else if KNOWN.swap(run, Relaxed) && !run && hidden() {
                icon(h, NIM_MODIFY, Some("Kamera bağlantısı sona erdi."));
            }
            let mut last = LAST.lock().unwrap();
            if *last != text {
                *last = text;
                icon(h, NIM_MODIFY, None);
            }
        }
        _ if m == restarted => icon(h, NIM_ADD, None),
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}
#[test]
fn menu_offers_what_is_possible() {
    let labels = |v: &[Item]| -> Vec<String> {
        v.iter()
            .map(|i| match i {
                Item::Act(t, _, on, check) => {
                    format!("{}{t}{}", if *on { "" } else { "-" }, if *check { "*" } else { "" })
                }
                Item::Sub(t, l) => format!("{t}/{}", l.len()),
                Item::Note(t) => format!("({t})"),
                Item::Line => "".into(),
            })
            .collect()
    };
    let sh = Shared::default();
    assert_eq!(labels(&menu(&sh.lock().unwrap())), ["Kadraj'ı aç", "(Bağlı değil)", "", "Çık"]);
    {
        let mut s = sh.lock().unwrap();
        (s.run, s.precise, s.frame) = (true, true, Some(video::Pic::blank()));
        for (n, x) in [("Duvar", -1.), ("Masa", 0.1)] {
            s.desk.lib.spots.push(studio::Spot { name: n.into(), at: (x, 0.) });
        }
        s.save_slot(2);
        (s.desk.cam.known, s.desk.cam.night) = (true, Some(1));
        let m = menu(&s);
        assert_eq!(
            labels(&m),
            ["Kadraj'ı aç", "(Canlı)", "", "Konumlar/2", "Presetler/1", "Gece modu/3", "", "Kamerayı kapat", "Bağlantıyı kes ve çık"]
        );
        let Item::Sub(_, night) = &m[5] else { panic!() };
        assert_eq!(labels(night), ["Otomatik", "Açık*", "Kapalı"]);
    }
    let ctx = egui::Context::default();
    assert!(!choose(&sh, &ctx, Act::Spot(1)));
    assert!(!choose(&sh, &ctx, Act::Night(2)));
    let mut s = sh.lock().unwrap();
    assert_eq!((s.desk.go, s.desk.cam.want_night), (Some((0.1, 0.)), Some(2)));
    // A camera that is off can only be switched on.
    (s.desk.cam.off, s.lost) = (true, true);
    let m = menu(&s);
    let Item::Sub(_, spots) = &m[3] else { panic!() };
    assert_eq!(labels(spots), ["-Duvar", "-Masa"]);
    assert_eq!(labels(&m)[7], "Kamerayı aç");
    drop(s);
    choose(&sh, &ctx, Act::Power(true));
    assert_eq!(sh.lock().unwrap().desk.cam.want_off, Some(false));
}
/// Hides and opens a real window from the icon and ends the process from there. Prints TEPSI TAMAM
/// at the end, because the process ends before the test does.
#[test]
#[ignore = "Opens a window and ends the test process"]
fn hides_and_ends_the_app() {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    struct Probe(Arc<Mutex<u32>>);
    impl eframe::App for Probe {
        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            *self.0.lock().unwrap() += 1;
            if hidden() {
                return;
            }
            egui::CentralPanel::default().show(ctx, |ui| ui.label("Kadraj test"));
            ctx.request_repaint_after(ms(50));
        }
    }
    let count = Arc::new(Mutex::new(0));
    let (sh, frames) = (Shared::default(), count.clone());
    sh.lock().unwrap().run = true;
    sh.lock().unwrap().desk.lib.shut = false;
    let cpu = || unsafe {
        let mut t = [std::mem::zeroed(); 4];
        let [a, b, k, u] = &mut t;
        GetProcessTimes(GetCurrentProcess(), a, b, k, u);
        [t[2], t[3]].iter().map(|f| f.dwLowDateTime as u64 / 10_000).sum::<u64>()
    };
    let visible = || unsafe { IsWindowVisible(MAIN.load(Relaxed) as HWND) != 0 };
    let sh2 = sh.clone();
    thread::spawn(move || {
        let check = |ok: bool, t: &str| {
            if !ok {
                eprintln!("TEPSI HATA: {t}");
                std::process::exit(3);
            }
        };
        thread::sleep(ms(900));
        check(visible() && READY.load(Relaxed), "acilmadi");
        check(hide(), "gizlenmedi");
        tell("Kadraj deneme bildirimi");
        thread::sleep(ms(400));
        check(!visible(), "gorunur kaldi");
        let ctx = link(|l| l.ctx.clone()).unwrap();
        let (begin, n) = (cpu(), *frames.lock().unwrap());
        for _ in 0..60 {
            // The picture thread asks for a new frame all the time.
            redraw(&ctx);
            thread::sleep(ms(33));
        }
        let used = cpu() - begin;
        eprintln!("gizliyken 2 sn: islemci {used} ms, cizim {}", *frames.lock().unwrap() - n);
        check(used < 400, "gizliyken islemci");
        unsafe { PostMessageW(ICON.load(Relaxed) as HWND, OPEN, 0, 0) };
        thread::sleep(ms(500));
        let n = *frames.lock().unwrap();
        thread::sleep(ms(400));
        check(visible() && *frames.lock().unwrap() > n, "geri gelmedi");
        hide();
        check(!choose(&sh2, &ctx, Act::Quit), "sira atlandi");
        eprintln!("TEPSI TAMAM");
        thread::sleep(ms(4000));
        check(false, "surec bitmedi");
    });
    eframe::run_native(
        "Kadraj test",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([300., 120.]).with_active(false),
            event_loop_builder: Some(Box::new(|b| {
                b.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |cc| {
            attach(sh, cc.egui_ctx.clone());
            if let RawWindowHandle::Win32(h) = cc.window_handle()?.as_raw() {
                start(h.hwnd.get());
            }
            Ok(Box::new(Probe(count)))
        }),
    )
    .unwrap();
}
