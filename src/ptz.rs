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
    let res = request(c, skew, path, service, action, body);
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
        let mut sock = TcpStream::connect_timeout(&(c.ip, 2020).into(), ms(1200))
            .map_err(|e| Trouble::Offline(format!("2020 portuna bağlanılamadı: {e}")))?;
        sock.set_read_timeout(Some(ms(2500)))?;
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
}
impl Motor {
    fn allowed(&self) -> bool {
        let s = self.sh.lock().unwrap();
        s.run && !s.desk.stop && !s.desk.privacy && s.desk.frozen.is_none()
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
        let xml = self.send("GetStatus", "")?;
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
    /// One arrow press: moves for `step` and goes on while the same arrow is held.
    fn drive(&mut self, dir: Point, step: u64) -> Result<()> {
        let (x, y, flip) = {
            let s = self.sh.lock().unwrap();
            (dir.0, dir.1, (s.desk.lib.flip_x, s.desk.lib.flip_y))
        };
        let to = (if flip.0 { -x } else { x }, if flip.1 { -y } else { y });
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
/// Follows the person with changing motor speeds and records where the camera looks.
#[derive(Default)]
struct Chase {
    drive: follow::Drive,
    asked: Option<Instant>,
    misses: u32,
}
impl Chase {
    fn step(&mut self, motor: &mut Motor, aim: Option<follow::Aim>) -> Result<()> {
        if self.asked.is_none_or(|t| t.elapsed() > ms(70)) {
            let begin = Instant::now();
            self.asked = Some(begin);
            let p = motor.angle()?;
            let mut s = motor.sh.lock().unwrap();
            s.pose.push_back((begin + begin.elapsed() / 2, p));
            while s.pose.len() > 40 {
                s.pose.pop_front();
            }
        }
        let last = motor.sh.lock().unwrap().pose.back().copied();
        let Some((t, pose)) = last else {
            return Ok(());
        };
        let order = self
            .drive
            .step(Instant::now(), pose, t.elapsed().as_secs_f32(), aim);
        motor.sh.lock().unwrap().pace = self.drive.speed();
        match order {
            follow::Order::Keep => Ok(()),
            follow::Order::Stop => motor.halt(),
            // Ends by itself after a second if the app or the network fails.
            follow::Order::Move((x, y)) => motor.send("ContinuousMove", &format!(r#"<t:Velocity><tt:PanTilt x="{x}" y="{y}"/></t:Velocity><t:Timeout>PT1S</t:Timeout>"#)).map(|_| ()),
        }
    }
}
pub fn start(c: Camera, sh: Shared) {
    thread::spawn(move || {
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
        };
        let mut misses = 0;
        if motor.link.is_some() {
            let known = motor.angle().is_ok();
            sh.lock().unwrap().precise = known;
        }
        let mut chase: Option<Chase> = None;
        let mut probe: Option<Instant> = None;
        loop {
            thread::sleep(ms(if chase.is_some() { 8 } else { 15 }));
            let (dir, refresh, goto, stop, step, aim, blind) = {
                let mut s = sh.lock().unwrap();
                if !s.run {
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
                )
            };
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
                let c = chase.get_or_insert_with(Chase::default);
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
