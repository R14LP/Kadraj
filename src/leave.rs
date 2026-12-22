//! Switching the camera off in order: turn to the waiting position, wait until it is there, then
//! switch off. The same order ends the connection.
use super::*;

/// Waits until `done` is true. False if the time is over or the connection has ended.
fn wait(sh: &Shared, limit: u64, done: impl Fn(&State) -> bool) -> bool {
    let begin = Instant::now();
    loop {
        {
            let s = sh.lock().unwrap();
            if done(&s) {
                return true;
            }
            if !s.run || begin.elapsed() > ms(limit) {
                return false;
            }
        }
        thread::sleep(ms(30));
    }
}
/// `end` also ends the connection. It can be asked for while the camera is already on its way.
pub fn start(sh: Shared, ctx: egui::Context, end: bool) {
    {
        let mut s = sh.lock().unwrap();
        if !s.run {
            return;
        }
        if end {
            // Nobody watches any more. A recording is finished and saved.
            s.desk.ending = true;
            s.cast = false;
            s.desk.record = false;
            s.desk.photo = None;
        }
        if s.desk.leaving.is_some() {
            return;
        }
        s.desk.leaving = Some("Kamera hazırlanıyor…".into());
        s.desk.frozen = None;
        s.stop_follow();
        s.manual();
        s.hold = None;
        s.desk.stop = false;
        s.desk.settled = false;
    }
    thread::spawn(move || {
        let res = run(&sh, &ctx);
        let mut s = sh.lock().unwrap();
        s.desk.leaving = None;
        // The user may have ended the connection in the meantime.
        if s.run && s.desk.ending {
            s.desk.failed = res.is_err();
            s.message = res.err().unwrap_or_default().into();
            s.frame = None;
            s.run = false;
        } else if s.run {
            s.notify(res.err().unwrap_or("Kamera kapatıldı"));
        }
        drop(s);
        tray::redraw(&ctx);
    });
}
fn run(sh: &Shared, ctx: &egui::Context) -> Result<(), &'static str> {
    let say = |t: &str| {
        sh.lock().unwrap().desk.leaving = Some(t.into());
        tray::redraw(ctx);
    };
    // Right after connecting, the camera settings may still be on their way.
    wait(sh, 10_000, |s| s.desk.cam.known || !s.desk.cam.alive);
    let switch = |s: &State| !s.desk.ending || s.desk.lib.shut;
    let turn = {
        let mut s = sh.lock().unwrap();
        let ready = s.precise && !s.lost && s.desk.motor_live && !s.desk.cam.off;
        let wanted = switch(&s) || s.desk.lib.home_exit;
        let at = s.home().filter(|_| ready && wanted);
        s.desk.go = at;
        at.is_some()
    };
    if turn {
        say("Bekleme konumuna dönülüyor…");
        // The camera is switched off even if it could not turn.
        wait(sh, 40_000, |s| s.desk.settled || !s.desk.motor_live);
    }
    {
        let mut s = sh.lock().unwrap();
        // The user has ended the connection at once.
        if !s.run || !switch(&s) || s.desk.cam.off {
            return Ok(());
        }
        if !s.desk.cam.known {
            return Err("Kamera kapatılamadı. TP-Link şifresi girilmemiş veya kabul edilmedi.");
        }
        s.desk.cam.want_off = Some(true);
    }
    say("Kamera kapatılıyor…");
    wait(sh, 15_000, |s| {
        let c = &s.desk.cam;
        c.off || !c.alive || (c.want_off.is_none() && !c.busy)
    });
    if sh.lock().unwrap().desk.cam.off {
        Ok(())
    } else {
        Err("Kamera kapatılamadı, hâlâ açık. Tapo uygulamasından kapatabilirsin.")
    }
}
