use super::*;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use roxmltree::Document;
use sha1::{Digest, Sha1};
use std::{
    io::{Read, Write},
    net::TcpStream,
};
fn escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
/// Why a request failed. The next step depends on it.
#[derive(Debug)]
enum Trouble {
    /// No connection to the camera.
    Offline(String),
    /// The camera did not accept the account or its timestamp.
    Login(String),
    /// The camera was reached but did not accept this form of the command.
    Refused(String),
}
impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Offline(t) | Self::Login(t) | Self::Refused(t)) = self;
        f.write_str(t)
    }
}
impl std::error::Error for Trouble {}
fn refused(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref(), Some(Trouble::Refused(_)))
}
/// Writes camera replies next to the app. Requests are never written because they hold the login.
fn note(line: &str) {
    if cfg!(test) {
        return;
    }
    log("motor-kayit", 300_000, line);
}
/// The reason inside a SOAP fault, or the start of the reply if there is none.
fn reason(status: &str, xml: &str) -> String {
    let found = Document::parse(xml.trim()).ok().and_then(|d| {
        let mut parts: Vec<String> = d
            .descendants()
            .filter(|e| matches!(e.tag_name().name(), "Value" | "Text" | "faultstring"))
            .filter_map(|e| Some(e.text()?.trim().to_owned()))
            .filter(|t| !t.is_empty())
            .collect();
        parts.dedup();
        (!parts.is_empty()).then(|| parts.join(" / "))
    });
    let text = found.unwrap_or_else(|| xml.split_whitespace().collect::<Vec<_>>().join(" "));
    let status = status.split_once(' ').map_or(status, |v| v.1);
    format!("{status} {}", text.chars().take(300).collect::<String>())
        .trim()
        .to_owned()
}
/// `skew` is the camera clock minus the PC clock in seconds. `None` sends no login.
const WSS: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-";
const TOKEN: &str =
    "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0";
fn call(
    c: &Camera,
    skew: Option<i64>,
    path: &str,
    service: &str,
    action: &str,
    body: &str,
) -> Result<String> {
    let begin = Instant::now();
    let res = request(c, skew, path, service, action, body, false);
    let took = begin.elapsed().as_millis();
    match &res {
        // Tracking sends these many times a second.
        Ok(_) if action == "GetStatus" => {}
        Ok(_) => note(&format!("{action} {body} -> tamam ({took} ms)")),
        Err(e) => note(&format!("{action} {body} -> HATA {e} ({took} ms)")),
    }
    res
}
fn request(
    c: &Camera,
    skew: Option<i64>,
    path: &str,
    service: &str,
    action: &str,
    body: &str,
    quick: bool,
) -> Result<String> {
    let nonce = rand::random::<[u8; 16]>();
    let now = (chrono::Utc::now() + chrono::Duration::seconds(skew.unwrap_or(0)))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let digest = B64.encode(
        Sha1::new()
            .chain_update(nonce)
            .chain_update(&now)
            .chain_update(&c.pass)
            .finalize(),
    );
    let ns = format!("http://www.onvif.org/{service}/wsdl");
    let login = format!(
        r#"<s:Header><w:Security xmlns:w="{WSS}secext-1.0.xsd" xmlns:u="{WSS}utility-1.0.xsd"><w:UsernameToken><w:Username>{}</w:Username><w:Password Type="{TOKEN}#PasswordDigest">{digest}</w:Password><w:Nonce>{}</w:Nonce><u:Created>{now}</u:Created></w:UsernameToken></w:Security></s:Header>"#,
        escape(&c.user),
        B64.encode(nonce)
    );
    let login = if skew.is_some() { &login } else { "" };
    let msg = format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">{login}<s:Body><t:{action} xmlns:t="{ns}" xmlns:tt="http://www.onvif.org/ver10/schema">{body}</t:{action}></s:Body></s:Envelope>"#
    );
    let mut auth = String::new();
    for _ in 0..5 {
        let mut sock = TcpStream::connect_timeout(&(c.ip, 2020).into(), ms(if quick { 300 } else { 1200 }))
            .map_err(|e| Trouble::Offline(format!("2020 portuna bağlanılamadı: {e}")))?;
        sock.set_read_timeout(Some(ms(if quick { 300 } else { 2500 })))?;
        sock.set_write_timeout(Some(ms(1000)))?;
        // The camera reads a request once and drops the connection if a part is missing.
        // So the whole request goes out in one write and stays below one network packet.
        let packet = format!("POST {path} HTTP/1.1\r\nHost: {}:2020\r\nConnection: close\r\n{auth}Content-Type: application/soap+xml; charset=utf-8\r\nContent-Length: {}\r\n\r\n{msg}", c.ip, msg.len());
        sock.set_nodelay(true)?;
        sock.write_all(packet.as_bytes())
            .map_err(|e| Trouble::Offline(format!("Komut gönderilemedi: {e}")))?;
        let mut buf = Vec::new();
        let mut block = [0; 8192];
        loop {
            // Some Tapo replies end early or reset the connection. What arrived is judged below.
            let n = match sock.read(&mut block) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            buf.extend(&block[..n]);
            ensure!(buf.len() < 2_000_000);
            if let Some(end) = buf.windows(4).position(|x| x == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..end]);
                if head.contains(" 401 ")
                    || head
                        .lines()
                        .filter_map(|l| l.split_once(':'))
                        .any(|(k, v)| {
                            k.eq_ignore_ascii_case("content-length")
                                && v.trim()
                                    .parse::<usize>()
                                    .is_ok_and(|n| n <= buf.len() - end - 4)
                        })
                    || buf.ends_with(b"\r\n0\r\n\r\n")
                {
                    break;
                }
            }
        }
        // Dropped without an answer, so the command was not carried out. Send it again.
        if buf.is_empty() {
            // The next question is worth more than a late answer.
            if quick {
                break;
            }
            thread::sleep(ms(15));
            continue;
        }
        let text = String::from_utf8_lossy(&buf);
        let status = text.lines().next().unwrap_or_default().trim();
        let Some((head, xml)) = text.split_once("\r\n\r\n") else {
            let t = format!("Yanıt yok veya eksik. {status}");
            return Err(Trouble::Refused(t.trim().into()).into());
        };
        if status.contains(" 401") {
            if !auth.is_empty() {
                return Err(Trouble::Login("401 Hesap kabul edilmedi".into()).into());
            }
            let challenge = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("www-authenticate")
                        .then_some(v.trim())
                })
                .context("digest")?;
            let ctx = digest_auth::AuthContext::new_post(
                c.user.as_str(),
                c.pass.as_str(),
                path,
                Some(msg.as_bytes()),
            );
            auth = format!(
                "Authorization: {}\r\n",
                digest_auth::parse(challenge)?.respond(&ctx)?
            );
            continue;
        }
        let fault = xml.contains("Fault>") || xml.contains(":Fault ");
        if !status.contains(" 200") || fault {
            let why = reason(status, xml);
            let low = why.to_lowercase();
            let login = low.contains("notauthorized")
                || low.contains("not authorized")
                || low.contains("authority failure");
            return Err(if login {
                Trouble::Login(why)
            } else {
                Trouble::Refused(why)
            }
            .into());
        }
        if head.to_lowercase().contains("transfer-encoding: chunked") {
            let mut rest = xml.as_bytes();
            let mut decoded = Vec::new();
            loop {
                let Some(i) = rest.windows(2).position(|v| v == b"\r\n") else {
                    break;
                };
                let n = usize::from_str_radix(std::str::from_utf8(&rest[..i])?.trim(), 16)?;
                rest = &rest[i + 2..];
                if n == 0 || rest.len() < n + 2 {
                    break;
                }
                decoded.extend_from_slice(&rest[..n]);
                rest = &rest[n + 2..];
            }
            return Ok(String::from_utf8(decoded)?);
        }
        return Ok(xml.to_owned());
    }
    Err(Trouble::Refused("Yanıt yok".into()).into())
}
/// Reads the camera's UTC clock from a GetSystemDateAndTime reply.
fn clock(xml: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let doc = Document::parse(xml).ok()?;
    let utc = doc
        .descendants()
        .find(|e| e.tag_name().name() == "UTCDateTime")?;
    let num = |name: &str| -> Option<u32> {
        utc.descendants()
            .find(|e| e.tag_name().name() == name)?
            .text()?
            .trim()
            .parse()
            .ok()
    };
    let day = chrono::NaiveDate::from_ymd_opt(num("Year")? as i32, num("Month")?, num("Day")?)?;
    Some(
        day.and_hms_opt(num("Hour")?, num("Minute")?, num("Second")?)?
            .and_utc(),
    )
}
struct Link {
    path: String,
    media: String,
    token: String,
    skew: i64,
}
fn discover(c: &Camera) -> Result<Link> {
    // The login carries a timestamp. A camera without internet can drift, so use its own clock.
    let skew = call(
        c,
        None,
        "/onvif/device_service",
        "ver10/device",
        "GetSystemDateAndTime",
        "",
    )
    .ok()
    .and_then(|xml| clock(&xml))
    .map_or(0, |t| (t - chrono::Utc::now()).num_seconds());
    let info = call(
        c,
        Some(skew),
        "/onvif/device_service",
        "ver10/device",
        "GetCapabilities",
        "<t:Category>All</t:Category>",
    )
    .unwrap_or_default();
    let path = |name: &str, default: &str| -> String {
        let doc = Document::parse(&info).ok();
        doc.as_ref()
            .and_then(|d| d.descendants().find(|e| e.tag_name().name() == name))
            .and_then(|e| {
                e.children()
                    .find(|n| n.tag_name().name() == "XAddr")?
                    .text()
            })
            .and_then(|s| url::Url::parse(s).ok())
            .map(|u| u.path().to_owned())
            .unwrap_or(default.into())
    };
    let profiles = call(
        c,
        Some(skew),
        &path("Media", "/onvif/media_service"),
        "ver10/media",
        "GetProfiles",
        "",
    )?;
    let doc = Document::parse(&profiles)?;
    let token = doc
        .descendants()
        .find(|e| e.tag_name().name() == "Profiles")
        .and_then(|n| n.attribute("token"))
        .context("profile")?;
    Ok(Link {
        path: path("PTZ", "/onvif/ptz_service"),
        media: path("Media", "/onvif/media_service"),
        token: escape(token),
        skew,
    })
}
// The timed move runs until Stop and ends by itself after a second. A move without a timeout is
// never used: the camera's default is 180 seconds, so a lost Stop would keep it turning.
const TIMED: usize = 0;
const RELATIVE: usize = 1;
const STOPS: [(&str, &str); 3] = [
    ("Stop", "<t:PanTilt>true</t:PanTilt>"),
    ("Stop", "<t:PanTilt>true</t:PanTilt><t:Zoom>true</t:Zoom>"),
    ("Stop", ""),
];
struct Motor {
    c: Camera,
    sh: Shared,
    link: Option<Link>,
    form: usize,
    stop: usize,
    /// The target of the last arrow press. The next press continues from there.
    target: Option<(Instant, Point)>,
}
impl Motor {
    fn allowed(&self) -> bool {
        let s = self.sh.lock().unwrap();
        // On the way out the camera turns even with a black screen.
        s.run
            && (s.desk.leaving.is_some()
                || !s.desk.stop && !s.desk.privacy && s.desk.frozen.is_none())
    }
    fn once(&self, action: &str, body: &str) -> Result<String> {
        let l = self.link.as_ref().context("ONVIF yanıt vermedi")?;
        let body = format!("<t:ProfileToken>{}</t:ProfileToken>{body}", l.token);
        call(&self.c, Some(l.skew), &l.path, "ver20/ptz", action, &body)
    }
    /// Reads the clock and profile again after a connection or login problem and retries once,
    /// because a restarted camera may have a different time.
    fn send(&mut self, action: &str, body: &str) -> Result<String> {
        match self.once(action, body) {
            Err(e) if !refused(&e) => {
                self.link = discover(&self.c).ok();
                ensure!(self.link.is_some() && self.allowed(), "{e}");
                self.once(action, body)
            }
            other => other,
        }
    }
    fn go(&mut self, (x, y): Point, step: u64) -> Result<()> {
        let mut last = None;
        for i in 0..2 {
            let form = (self.form + i) % 2;
            let (action, body) = if form == TIMED {
                (
                    "ContinuousMove",
                    format!(
                        r#"<t:Velocity><tt:PanTilt x="{x}" y="{y}"/></t:Velocity><t:Timeout>PT1S</t:Timeout>"#
                    ),
                )
            } else {
                // Positions grow to the left while velocities grow to the right.
                let k = step as f32 / 1500.;
                (
                    "RelativeMove",
                    format!(
                        r#"<t:Translation><tt:PanTilt x="{:.3}" y="{:.3}"/></t:Translation>"#,
                        -x * k,
                        y * k
                    ),
                )
            };
            match self.send(action, &body) {
                Ok(_) => {
                    self.form = form;
                    return Ok(());
                }
                Err(e) if refused(&e) && self.allowed() => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap())
    }
    /// Never blocked by the stop or privacy state.
    fn halt(&mut self) -> Result<()> {
        let mut last = None;
        for i in 0..STOPS.len() {
            let n = (self.stop + i) % STOPS.len();
            let (action, body) = STOPS[n];
            match self.once(action, body) {
                Ok(_) => {
                    self.stop = n;
                    return Ok(());
                }
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap())
    }
    /// The current angle in position units.
    fn angle(&mut self) -> Result<Point> {
        position(&self.send("GetStatus", "")?)
    }
    /// Turns to an angle. The camera starts and brakes the motor itself, which is quiet. A speed
    /// value must not be added: with one, a C211 crawls.
    fn turn(&mut self, (x, y): Point) -> Result<()> {
        let (x, y) = (x.clamp(-1., 1.), y.clamp(-1., 1.));
        let body =
            format!(r#"<t:Position><tt:PanTilt x="{x:.4}" y="{y:.4}"/></t:Position>"#);
        self.send("AbsoluteMove", &body).map(|_| ())
    }
    /// Waits until the camera looks at `at`. False if it stopped somewhere else, `None` if
    /// `stop` or the end of the connection came first.
    fn arrive(&mut self, at: Point, stop: impl Fn(&State) -> bool) -> Option<bool> {
        let begin = Instant::now();
        let mut last = (Instant::now(), (9f32, 9f32));
        while begin.elapsed() < ms(16_000) {
            thread::sleep(ms(150));
            {
                let s = self.sh.lock().unwrap();
                if !s.run || stop(&s) {
                    return None;
                }
            }
            let Ok(p) = self.angle() else { continue };
            if (p.0 - at.0).abs() < 0.02 && (p.1 - at.1).abs() < 0.03 {
                return Some(true);
            }
            // Reports can stand still for half a second although the camera turns.
            if (p.0 - last.1 .0).abs() + (p.1 - last.1 .1).abs() > 0.004 {
                last = (Instant::now(), p);
            } else if last.0.elapsed() > ms(1500) {
                break;
            }
        }
        Some(false)
    }
    /// One arrow press by angle: a small step, or on to the end while the arrow is held.
    fn steer(&mut self, dir: Point, to: Point, step: u64) -> Result<()> {
        let here = self.angle()?;
        let from = self.target.filter(|t| t.0.elapsed() < ms(700));
        let from = from.map_or(here, |t| t.1);
        // Positions grow to the left while the arrows count to the right.
        let way = (-to.0.signum() * to.0.abs().ceil(), to.1.signum() * to.1.abs().ceil());
        let k = step as f32 / 1000.;
        let goal = (
            (from.0 + way.0 * follow::PACE.0 * k).clamp(-1., 1.),
            (from.1 + way.1 * follow::PACE.1 * k).clamp(-1., 1.),
        );
        self.turn(goal)?;
        self.target = Some((Instant::now(), goal));
        let begin = Instant::now();
        let mut far = false;
        while self.allowed() {
            let (next, held) = {
                let s = self.sh.lock().unwrap();
                let held = s.hold.is_some_and(|(d, t)| d == dir && t.elapsed() < ms(160));
                (s.command.is_some(), held)
            };
            if next || !held {
                break;
            }
            if !far && begin.elapsed() > ms(320) {
                far = true;
                self.target = None;
                let end = |w: f32, now: f32| if w == 0. { now } else { w };
                self.turn((end(way.0, goal.0), end(way.1, goal.1)))?;
            }
            thread::sleep(ms(10));
        }
        if far || !self.allowed() {
            self.target = None;
            return self.halt();
        }
        Ok(())
    }
    /// Shows or removes the date and time that the camera writes into the picture.
    fn clock(&mut self, show: bool) -> Result<()> {
        let l = self.link.as_ref().context("ONVIF yanıt vermedi")?;
        let ask = |action: &str, body: &str| {
            call(&self.c, Some(l.skew), &l.media, "ver10/media", action, body)
        };
        let list = ask("GetOSDs", "")?;
        let doc = Document::parse(list.trim())?;
        let found: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "OSDs")
            .filter(|n| n.descendants().any(|t| t.text() == Some("DateAndTime")))
            .filter_map(|n| n.attribute("token"))
            .collect();
        if show && found.is_empty() {
            ask("CreateOSD", r#"<t:OSD token="timeOSD"><tt:VideoSourceConfigurationToken>vsconf</tt:VideoSourceConfigurationToken><tt:Type>Text</tt:Type><tt:Position><tt:Type>Custom</tt:Type><tt:Pos x="-1" y="1"/></tt:Position><tt:TextString><tt:Type>DateAndTime</tt:Type><tt:DateFormat>yyyy-MM-dd</tt:DateFormat><tt:TimeFormat>HH:mm:ss</tt:TimeFormat></tt:TextString></t:OSD>"#)?;
        }
        for token in found.iter().filter(|_| !show) {
            ask("DeleteOSD", &format!("<t:OSDToken>{}</t:OSDToken>", escape(token)))?;
        }
        Ok(())
    }
    /// One arrow press: moves for `step` and goes on while the same arrow is held.
    fn drive(&mut self, dir: Point, step: u64) -> Result<()> {
        let (x, y, flip, precise) = {
            let s = self.sh.lock().unwrap();
            (dir.0, dir.1, (s.desk.lib.flip_x, s.desk.lib.flip_y), s.precise)
        };
        let to = (if flip.0 { -x } else { x }, if flip.1 { -y } else { y });
        if precise {
            match self.steer(dir, to, step) {
                // Without position moves the timed form below still works.
                Err(e) if refused(&e) && self.allowed() => {}
                other => return other,
            }
        }
        let mut res = self.go(to, step);
        let begin = Instant::now();
        let mut sent = begin;
        let mut next = false;
        while res.is_ok() && self.allowed() {
            // A new press starts at once instead of waiting for this step to end.
            next = self.sh.lock().unwrap().command.is_some();
            if next {
                break;
            }
            let held = self
                .sh
                .lock()
                .unwrap()
                .hold
                .is_some_and(|(d, t)| d == dir && t.elapsed() < ms(250));
            let short = self.form != RELATIVE && begin.elapsed() < ms(step);
            if !held && !short {
                break;
            }
            // Renew before the one second limit of the timed form ends.
            let renew = [600, 60][self.form];
            if held && sent.elapsed() > ms(renew) {
                // A long press turns faster.
                let to = (to.0 * 1.6, to.1 * 1.6);
                res = self.go(to, step);
                sent = Instant::now();
            }
            thread::sleep(ms(10));
        }
        // A refused move may still have started the motor.
        if !next && (self.form != RELATIVE || res.is_err()) {
            let stopped = self.halt();
            // Without a working Stop only fixed steps are safe.
            if stopped.is_err() && res.is_ok() {
                self.form = RELATIVE;
                note("Durdurma çalışmadı. Sabit adımlı harekete geçildi.");
            }
        }
        res
    }
}
fn positions(xml: &str) -> Result<Vec<(String, String)>> {
    let doc = Document::parse(xml)?;
    Ok(doc
        .descendants()
        .filter(|n| n.tag_name().name() == "Preset")
        .filter_map(|n| {
            let token = n.attribute("token")?;
            let name = n
                .children()
                .find(|p| p.tag_name().name() == "Name")
                .and_then(|p| p.text())
                .unwrap_or(token);
            Some((name.chars().take(32).collect(), escape(token)))
        })
        .take(64)
        .collect())
}
/// The angle in a GetStatus reply.
fn position(xml: &str) -> Result<Point> {
    let doc = Document::parse(xml.trim())?;
    let p = doc
        .descendants()
        .find(|e| {
            e.tag_name().name() == "PanTilt"
                && e.parent()
                    .is_some_and(|p| p.tag_name().name() == "Position")
        })
        .context("Konum yok")?;
    let axis = |n| -> Result<f32> { Ok(p.attribute(n).context("Konum yok")?.trim().parse()?) };
    Ok((axis("x")?, axis("y")?))
}
/// Asks for the angle again and again in its own thread, because an answer can take half a
/// second. Moves must not wait for it.
struct Poll {
    angles: std::sync::mpsc::Receiver<(Instant, Point)>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}
impl Poll {
    fn new(motor: &Motor) -> Option<Self> {
        let (c, l) = (motor.c.clone(), motor.link.as_ref()?);
        let (path, skew) = (l.path.clone(), l.skew);
        let body = format!("<t:ProfileToken>{}</t:ProfileToken>", l.token);
        let (send, angles) = std::sync::mpsc::channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let end = stop.clone();
        thread::spawn(move || {
            while !end.load(std::sync::atomic::Ordering::Relaxed) {
                let begin = Instant::now();
                let xml = request(&c, Some(skew), &path, "ver20/ptz", "GetStatus", &body, true);
                if let Ok(p) = xml.and_then(|x| position(&x)) {
                    if send.send((begin + begin.elapsed() / 2, p)).is_err() {
                        return;
                    }
                }
                thread::sleep(ms(60).saturating_sub(begin.elapsed()).max(ms(10)));
            }
        });
        Some(Self { angles, stop })
    }
}
impl Drop for Poll {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
/// Follows the person with position moves and records where the camera looks.
struct Chase {
    drive: follow::Drive,
    poll: Option<Poll>,
    guide: follow::Guide,
    heard: Instant,
    misses: u32,
}
impl Chase {
    fn step(&mut self, motor: &mut Motor, aim: Option<follow::Aim>) -> Result<()> {
        let news: Vec<_> = self.poll.iter().flat_map(|p| p.angles.try_iter()).collect();
        if !news.is_empty() {
            self.heard = Instant::now();
        }
        let pose = {
            let mut s = motor.sh.lock().unwrap();
            for (t, p) in news {
                self.guide.report(&mut s.pose, t, p);
            }
            self.guide.fill(&mut s.pose, Instant::now());
            s.pose.back().map(|p| p.1)
        };
        if self.heard.elapsed() > ms(4000) {
            // Finds the camera again after a restart, or fails and ends the precise mode.
            motor.angle()?;
            self.poll = Poll::new(motor);
            self.heard = Instant::now();
        }
        let Some(pose) = pose else {
            return Ok(());
        };
        let now = Instant::now();
        let order = self.drive.step(now, pose, 0., aim);
        let speed = self.drive.speed();
        self.guide.velocity(speed);
        motor.sh.lock().unwrap().goal = (speed != (0., 0.)).then_some(speed);
        match order {
            follow::Order::Keep => Ok(()),
            follow::Order::Stop => motor.halt(),
            // Proportional velocity move with a 2-second safety timeout to avoid mid-turn renewals.
            follow::Order::Move((x, y)) => motor
                .send(
                    "ContinuousMove",
                    &format!(
                        r#"<t:Velocity><tt:PanTilt x="{x}" y="{y}"/></t:Velocity><t:Timeout>PT2S</t:Timeout>"#
                    ),
                )
                .map(|_| ()),
        }
    }
}
/// Tells the window when the motor thread is done, so closing the app can wait for it.
struct Live(Shared);
impl Drop for Live {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            s.desk.motor_live = false;
        }
    }
}
pub fn start(c: Camera, sh: Shared) {
    sh.lock().unwrap().desk.motor_live = true;
    thread::spawn(move || {
        let _live = Live(sh.clone());
        let untouched = sh.lock().unwrap().desk.used;
        loop {
            thread::sleep(ms(100));
            let s = sh.lock().unwrap();
            if !s.run {
                return;
            }
            if s.frame.is_some() {
                break;
            }
        }
        note("---- Yeni bağlantı ----");
        let link = discover(&c).ok();
        sh.lock().unwrap().ptz = if link.is_some() {
            "ONVIF hazır"
        } else {
            "ONVIF yanıt vermedi. Oklarla tekrar dene."
        }
        .into();
        let mut motor = Motor {
            c,
            sh: sh.clone(),
            link,
            form: TIMED,
            stop: 0,
            target: None,
        };
        let mut misses = 0;
        if motor.link.is_some() {
            let known = motor.angle().is_ok();
            sh.lock().unwrap().precise = known;
        }
        // The chosen first view. It waits for a camera that answers late, but not if the user
        // has done something in the meantime.
        let opened = Instant::now();
        let mut asked = None::<Instant>;
        let mut first = Some(untouched);
        let mut chase: Option<Chase> = None;
        let mut probe: Option<Instant> = None;
        // The camera shows the date unless it was removed.
        let mut clock = true;
        let mut parked = None;
        loop {
            thread::sleep(ms(if chase.is_some() { 8 } else { 15 }));
            let (dir, refresh, goto, stop, step, aim, blind, go, add, show, used) = {
                let mut s = sh.lock().unwrap();
                if !s.run {
                    let home = s.home().filter(|_| {
                        s.desk.lib.home_exit && s.precise && !s.desk.ending && !s.desk.cam.off
                    });
                    drop(s);
                    if let Some(at) = home {
                        let _ = motor.turn(at);
                    } else if chase.is_some() {
                        let _ = motor.halt();
                    }
                    return;
                }
                (
                    s.command.take(),
                    std::mem::take(&mut s.desk.refresh),
                    s.desk.goto.take(),
                    std::mem::take(&mut s.desk.stop),
                    s.desk.lib.step.clamp(60, 600),
                    s.following().then_some(s.aim),
                    s.stepped() && !s.lost && !s.desk.privacy && s.desk.frozen.is_none(),
                    s.desk.go.take(),
                    s.desk.add.take(),
                    s.desk.lib.clock,
                    s.desk.used,
                )
            };
            let mut fresh = false;
            let go = go.or_else(|| {
                let before = first?;
                let s = sh.lock().unwrap();
                let (at, ready, idle) = (s.start(), s.precise, s.mode == 0 && used == before);
                drop(s);
                if !idle || at.is_none() || opened.elapsed() > ms(60000) {
                    first = None;
                    return None;
                }
                if !ready {
                    if asked.is_some_and(|t| t.elapsed() < ms(5000)) {
                        return None;
                    }
                    asked = Some(Instant::now());
                    if motor.link.is_none() {
                        motor.link = discover(&motor.c).ok();
                    }
                    if motor.link.is_none() || motor.angle().is_err() {
                        return None;
                    }
                    let mut s = sh.lock().unwrap();
                    s.precise = true;
                    s.ptz = "ONVIF hazır".into();
                }
                first = None;
                fresh = true;
                at
            });
            if show != clock && motor.link.is_some() {
                clock = show;
                if motor.clock(show).is_err() {
                    sh.lock().unwrap().notify("Tarih ve saat yazısı değiştirilemedi");
                }
            }
            if let Some(name) = add {
                let at = motor.angle();
                let mut s = sh.lock().unwrap();
                if let Ok(at) = at {
                    let name = match name.trim() {
                        "" => format!("Konum {}", s.desk.lib.spots.len() + 1),
                        t => t.to_owned(),
                    };
                    s.notify(format!("Konum eklendi  ·  {name}"));
                    s.desk.lib.spots.push(studio::Spot { name, at });
                } else {
                    s.notify("Kameranın açısı okunamadı");
                }
            }
            if let (None, true) = (aim, chase.is_some()) {
                // Tracking ended. Do not finish the last turn.
                chase = None;
                let mut s = sh.lock().unwrap();
                s.aim = None;
                s.pose.clear();
                drop(s);
                let _ = motor.halt();
            }
            if let (Some(aim), false) = (aim, refresh || stop) {
                let c = chase.get_or_insert_with(|| Chase {
                    drive: Default::default(),
                    poll: Poll::new(&motor),
                    guide: Default::default(),
                    heard: Instant::now(),
                    misses: 0,
                });
                if c.step(&mut motor, aim).is_err() {
                    c.misses += 1;
                    if c.misses >= 6 {
                        note("Konumla takip çalışmadı. Adımlı takibe geçildi.");
                        sh.lock().unwrap().precise = false;
                        probe = Some(Instant::now());
                    }
                } else {
                    c.misses = 0;
                }
                continue;
            }
            if let (Some(at), false) = (go, stop) {
                let leaving = sh.lock().unwrap().desk.leaving.is_some();
                // A camera that was just switched on can ignore the first order.
                for _ in 0..if fresh || leaving { 2 } else { 1 } {
                    if !motor.allowed() {
                        break;
                    }
                    if motor.turn(at).is_err() {
                        sh.lock().unwrap().notify("Konuma gidilemedi");
                        break;
                    }
                    if !(fresh || leaving) {
                        break;
                    }
                    let other = |s: &State| {
                        let busy = s.mode != 0 || s.command.is_some() || s.desk.go.is_some();
                        !leaving && (busy || s.desk.used != used || s.desk.leaving.is_some())
                    };
                    if motor.arrive(at, other) != Some(false) {
                        break;
                    }
                }
                if leaving {
                    sh.lock().unwrap().desk.settled = true;
                }
                parked = None;
                continue;
            }
            // Nobody uses the camera: go to the waiting position once.
            let rest = {
                let s = sh.lock().unwrap();
                s.rest().filter(|_| s.precise && !s.lost && parked != Some(used))
            };
            if let Some((at, after)) = rest {
                if used.is_none_or(|t| t.elapsed().as_secs_f32() > after) && motor.allowed() {
                    parked = Some(used);
                    let away = motor
                        .angle()
                        .is_ok_and(|p| (p.0 - at.0).abs() + (p.1 - at.1).abs() > 0.02);
                    if away && motor.turn(at).is_ok() {
                        sh.lock().unwrap().notify("Bekleme konumuna dönülüyor");
                    }
                }
            }
            if dir.is_none() && !refresh && goto.is_none() && !stop {
                // One lost reply must not leave tracking in the coarse mode for the whole session.
                if blind && probe.is_none_or(|t| t.elapsed() > ms(15000)) {
                    probe = Some(Instant::now());
                    if motor.link.is_none() {
                        motor.link = discover(&motor.c).ok();
                    }
                    if motor.link.is_some() && motor.angle().is_ok() {
                        note("Konum okunuyor. Konumla takibe geçildi.");
                        let mut s = sh.lock().unwrap();
                        s.precise = true;
                        s.ptz = "ONVIF hazır".into();
                    }
                }
                continue;
            }
            if motor.link.is_none() {
                motor.link = discover(&motor.c).ok();
            }
            if motor.link.is_none() {
                sh.lock().unwrap().ptz = "Hesabı ve 2020 portunu kontrol et.".into();
                continue;
            }
            if stop {
                let _ = motor.halt();
                continue;
            }
            if refresh {
                let list = motor.send("GetPresets", "").and_then(|xml| positions(&xml));
                let mut s = sh.lock().unwrap();
                s.desk.position_msg = match &list {
                    Ok(v) if v.is_empty() => "Konum bulunamadı",
                    Err(_) => "Kamera konumları okunamadı",
                    _ => "",
                }
                .into();
                s.desk.positions = list.unwrap_or_default();
                continue;
            }
            if !motor.allowed() {
                continue;
            }
            if let Some(t) = goto {
                let body = format!("<t:PresetToken>{t}</t:PresetToken>");
                let ok = motor.send("GotoPreset", &body).is_ok();
                sh.lock().unwrap().notify(if ok {
                    "Konum komutu gönderildi"
                } else {
                    "Konuma gidilemedi"
                });
                continue;
            }
            let Some(dir) = dir else {
                continue;
            };
            let res = motor.drive(dir, step);
            let mut s = sh.lock().unwrap();
            match res {
                Ok(()) => {
                    misses = 0;
                    s.ptz = "ONVIF hazır".into();
                }
                // The user stopped it. That is not a camera fault.
                Err(_) if s.desk.stop || s.desk.privacy => {}
                Err(e) => {
                    misses += 1;
                    let why: String = e.to_string().chars().take(140).collect();
                    s.ptz = format!("Kamera hareketi kabul etmedi: {why}");
                    // One lost command must not end tracking.
                    if misses >= 3 && s.mode != 0 {
                        s.mode = 0;
                        s.target = None;
                        s.ptz.push_str(" Takip kapatıldı.");
                    }
                }
            }
        }
    });
}
#[test]
fn reads_positions() {
    let p = positions(
        r#"<r><Preset token="1&amp;2"><Name>Masa</Name></Preset><Preset token="3"/></r>"#,
    )
    .unwrap();
    assert_eq!(p[0], ("Masa".into(), "1&amp;2".into()));
    assert_eq!(p[1].0, "3");
}
#[test]
fn reads_clock() {
    let t = clock(
        r#"<r xmlns:tt="x"><tt:UTCDateTime><tt:Time><tt:Hour>7</tt:Hour><tt:Minute>5</tt:Minute><tt:Second>9</tt:Second></tt:Time><tt:Date><tt:Year>2024</tt:Year><tt:Month>1</tt:Month><tt:Day>2</tt:Day></tt:Date></tt:UTCDateTime><tt:LocalDateTime><tt:Time><tt:Hour>10</tt:Hour></tt:Time></tt:LocalDateTime></r>"#,
    )
    .unwrap();
    assert_eq!(t.to_rfc3339(), "2024-01-02T07:05:09+00:00");
    assert!(clock("<r/>").is_none());
}
#[test]
fn reads_fault() {
    let xml = r#"<e:Envelope xmlns:e="x"><e:Body><e:Fault><e:Code><e:Value>e:Sender</e:Value><e:Subcode><e:Value>ter:NotAuthorized</e:Value></e:Subcode></e:Code><e:Reason><e:Text>Authority failure</e:Text></e:Reason></e:Fault></e:Body></e:Envelope>"#;
    assert_eq!(
        reason("HTTP/1.1 400 Bad Request", xml),
        "400 Bad Request e:Sender / ter:NotAuthorized / Authority failure"
    );
    assert_eq!(reason("HTTP/1.1 500 Error", ""), "500 Error");
}

/// Watches the running camera without moving it. Prints numbers and saves only the lower left
/// corner, where the camera writes its logo.
#[test]
#[ignore = "Watches the real camera"]
fn watch_real_camera() {
    let cfg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(file("ayarlar.json")).unwrap()).unwrap();
    let a = account::Account::load().unwrap();
    let c = Camera {
        ip: cfg["ip"].as_str().unwrap().parse().unwrap(),
        user: a.user,
        pass: a.pass,
        stream: std::env::var("KADRAJ_AKIS").map_or(1, |v| v.parse().unwrap()),
        demo: false,
    };
    let sh = Arc::new(Mutex::new(State {
        run: true,
        ..Default::default()
    }));
    video::start(c.clone(), sh.clone(), egui::Context::default());
    let begin = Instant::now();
    let s2 = sh.clone();
    let poll = thread::spawn(move || {
        let link = discover(&c).ok();
        let mut m = Motor {
            c,
            sh: s2,
            link,
            form: 0,
            stop: 0,
            target: None,
        };
        let mut out = Vec::new();
        let drive = std::env::var_os("KADRAJ_OYNAT").is_some();
        let home = m.angle().unwrap();
        let mut plan = [(0.15, 0.), (-0.15, 0.), (0., 0.), (0., 0.12), (0., 0.), (0.1, 0.), (0., 0.)]
            .into_iter()
            .enumerate();
        let mut next = plan.next();
        while begin.elapsed() < ms(std::env::var("KADRAJ_SURE").map_or(24_000, |v| v.parse().unwrap())) {
            let t = Instant::now();
            if let Some((i, d)) = next.filter(|n| drive && begin.elapsed() > ms(4000 + n.0 as u64 * 2600)) {
                let _ = m.turn((home.0 + d.0, home.1 + d.1));
                println!("G {i} {}", begin.elapsed().as_millis());
                next = plan.next();
            }
            if let Ok(p) = m.angle() {
                out.push((begin.elapsed() - t.elapsed() / 2, p));
            }
            thread::sleep(ms(35));
        }
        out
    });
    let (mut prev, mut last, mut guess) = (None::<motion::Small>, None, (0., 0.));
    let mut corner = false;
    while begin.elapsed() < ms(std::env::var("KADRAJ_SURE").map_or(24_000, |v| v.parse().unwrap())) {
        thread::sleep(ms(3));
        let (raw, t) = {
            let s = sh.lock().unwrap();
            (s.raw.clone(), s.last)
        };
        let Some(raw) = raw.filter(|_| last != Some(t)) else {
            continue;
        };
        last = Some(t);
        let now = motion::Small::new(&raw);
        let begun = Instant::now();
        let d = prev.as_ref().and_then(|p| p.shift(&now, guess));
        guess = d.unwrap_or((0., 0.));
        println!("V {} {:?} {:?}", (t - begin).as_millis(), d, begun.elapsed().as_micros());
        prev = Some(now);
        if !corner {
            corner = true;
            let (w, h) = (raw.w * 22 / 100, raw.h * 14 / 100);
            let y0 = raw.h - h;
            let mut pgm = format!("P5 {w} {h} 255\n").into_bytes();
            for y in y0..raw.h {
                pgm.extend(&raw.data[y * raw.w..y * raw.w + w]);
            }
            std::fs::write(std::env::var("KADRAJ_KOSE").unwrap(), pgm).unwrap();
            println!("boyut {} {}", raw.w, raw.h);
        }
    }
    for (t, p) in poll.join().unwrap() {
        println!("P {} {} {}", t.as_millis(), p.0, p.1);
    }
    sh.lock().unwrap().run = false;
}
/// Only reads: how often the angle arrives while tracking, and the longest gap.
#[test]
#[ignore = "Asks the real camera"]
fn poll_real_camera() {
    let cfg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(file("ayarlar.json")).unwrap()).unwrap();
    let a = account::Account::load().unwrap();
    let c = Camera {
        ip: cfg["ip"].as_str().unwrap().parse().unwrap(),
        user: a.user,
        pass: a.pass,
        stream: 1,
        demo: false,
    };
    let link = discover(&c).ok();
    let motor = Motor {
        c,
        sh: Default::default(),
        link,
        form: 0,
        stop: 0,
        target: None,
    };
    let poll = Poll::new(&motor).unwrap();
    thread::sleep(ms(10_000));
    let all: Vec<_> = poll.angles.try_iter().collect();
    let mut gaps: Vec<_> = all.windows(2).map(|w| (w[1].0 - w[0].0).as_millis()).collect();
    gaps.sort();
    let n = gaps.len();
    eprintln!("aci: {} okuma, aralik orta {} ms, %90 {} ms, en uzun {} ms", n + 1, gaps[n / 2], gaps[n * 9 / 10], gaps[n - 1]);
    assert!(n > 50);
}
