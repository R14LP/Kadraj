//! Night mode and the camera's own on/off switch. ONVIF does not offer them on the C211, so this
//! speaks the local protocol of the Tapo app. The login is SPAKE2+: the TP-Link password proves
//! itself without being sent, and nothing leaves the local network. Ported from pytapo
//! (MIT, Juraj Nyíri) and tapo-v4-protocol (MIT, freeKC).
use super::*;
use aes::Aes128;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ccm::{
    aead::{Aead, KeyInit},
    consts::{U12, U16},
    Ccm,
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::{
    elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint},
    AffinePoint, EncodedPoint, ProjectivePoint, Scalar,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
};
const M: &str = "02886e2f97ace46e55ba9dd7242579f2993b64e16ef3dcab95afd497333d8fa12f";
const N: &str = "03d8bbd6c639c62937b04d997f38c3770719c629d7014d49a24b4f98baa1292b49";

/// The camera refused the password. Repeating it can lock the login for a while.
#[derive(Debug)]
struct Rejected(Option<i64>);
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kamera bu şifreyi kabul etmedi.")?;
        self.0.map_or(Ok(()), |n| write!(f, " Kalan deneme: {n}."))
    }
}
impl std::error::Error for Rejected {}

fn hex(v: &[u8]) -> String {
    v.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(t: &str) -> Vec<u8> {
    (0..t.len() / 2)
        .map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}
fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into()
}
fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
    m.update(data);
    m.finalize().into_bytes().to_vec()
}
fn derive(ikm: &[u8], salt: Option<&[u8]>, info: &[u8], n: usize) -> Vec<u8> {
    let mut out = vec![0; n];
    Hkdf::<Sha256>::new(salt, ikm).expand(info, &mut out).unwrap();
    out
}
/// A big-endian number of any length, reduced to the group order.
fn scalar(v: &[u8]) -> Scalar {
    v.iter().fold(Scalar::ZERO, |a, &b| {
        a * Scalar::from(256u64) + Scalar::from(b as u64)
    })
}
fn point(v: &[u8]) -> Result<ProjectivePoint> {
    let p = EncodedPoint::from_bytes(v).ok().context("nokta")?;
    let p: Option<AffinePoint> = AffinePoint::from_encoded_point(&p).into();
    Ok(p.context("nokta")?.into())
}
fn encode(p: ProjectivePoint) -> Vec<u8> {
    p.to_affine().to_encoded_point(false).as_bytes().to_vec()
}
/// SHA-256-crypt ("$5$") by Ulrich Drepper.
fn shadow(key: &str, prefix: &str) -> Result<String> {
    let mut rest = prefix.strip_prefix("$5$").unwrap_or(prefix);
    let mut rounds = 5000usize;
    let mut shown = String::new();
    if let Some((n, tail)) = rest.strip_prefix("rounds=").and_then(|r| r.split_once('$')) {
        rounds = n.parse::<usize>()?.clamp(1000, 5_000_000);
        shown = format!("rounds={rounds}$");
        rest = tail;
    }
    let salt: String = rest.split('$').next().unwrap_or_default().chars().take(16).collect();
    let (k, s) = (key.as_bytes(), salt.as_bytes());
    let fill = |d: &[u8], n: usize| d.iter().copied().cycle().take(n).collect::<Vec<u8>>();
    let b = sha(&[k, s, k]);
    let mut a = [k, s, &fill(&b, k.len())].concat();
    let mut n = k.len();
    while n > 0 {
        a.extend(if n & 1 == 1 { &b[..] } else { k });
        n >>= 1;
    }
    let mut c = sha(&[&a]);
    let p = fill(&sha(&[&k.repeat(k.len())]), k.len());
    let q = fill(&sha(&[&s.repeat(16 + c[0] as usize)]), s.len());
    for i in 0..rounds {
        let odd = i & 1 == 1;
        let old = c;
        c = sha(&[
            if odd { &p } else { &old },
            if i % 3 != 0 { &q } else { &[] },
            if i % 7 != 0 { &p } else { &[] },
            if odd { &old } else { &p },
        ]);
    }
    const SET: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut out = String::new();
    let mut put = |mut v: u32, n: usize| {
        for _ in 0..n {
            out.push(SET[(v & 63) as usize] as char);
            v >>= 6;
        }
    };
    let (mut x, mut y, mut z) = (0, 10, 20);
    for _ in 0..10 {
        put((c[x] as u32) << 16 | (c[y] as u32) << 8 | c[z] as u32, 4);
        (x, y, z) = (z + 1, x + 1, y + 1);
    }
    put((c[31] as u32) << 8 | c[30] as u32, 3);
    Ok(format!("$5${shown}{salt}${out}"))
}
/// The form of the password that the camera asks for.
fn credential(code: &str, extra: &Value) -> Result<String> {
    if extra.is_null() || extra.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(code.into());
    }
    let id = &extra["params"]["passwd_id"];
    let id = id.as_u64().or_else(|| id.as_str()?.parse().ok());
    match (extra["type"].as_str(), id) {
        (Some("password_shadow"), Some(5)) => {
            shadow(code, extra["params"]["passwd_prefix"].as_str().unwrap_or_default())
        }
        (Some("password_shadow"), Some(2)) => Ok(hex(&<sha1::Sha1 as sha1::Digest>::digest(code))),
        _ => bail!("Kamera bilinmeyen bir giriş türü istiyor."),
    }
}
/// The client side of one key exchange.
struct Exchange {
    share: Vec<u8>,
    confirm: Vec<u8>,
    expected: Vec<u8>,
    key: Vec<u8>,
    nonce: Vec<u8>,
}
fn exchange(reg: &Value, random: &[u8], cred: &str, secret: &[u8]) -> Result<Exchange> {
    let get = |k: &str| -> Result<Vec<u8>> { Ok(B64.decode(reg[k].as_str().context("giriş")?)?) };
    let rounds = reg["iterations"].as_u64().context("giriş")?;
    ensure!((1..=2_000_000).contains(&rounds), "giriş");
    let mut dk = [0; 80];
    pbkdf2::pbkdf2_hmac::<Sha256>(cred.as_bytes(), &get("dev_salt")?, rounds as u32, &mut dk);
    let (w0, w1, x) = (scalar(&dk[..40]), scalar(&dk[40..]), scalar(secret));
    let (m, n) = (point(&unhex(M))?, point(&unhex(N))?);
    let y = point(&get("dev_share")?)?;
    let (share, y_bytes) = (encode(ProjectivePoint::GENERATOR * x + m * w0), encode(y));
    let h = y - n * w0;
    let context = sha(&[b"PAKE V1", random, &get("dev_random")?]);
    let mut t = Vec::new();
    for part in [
        &context[..],
        &[],
        &[],
        &encode(m),
        &encode(n),
        &share,
        &y_bytes,
        &encode(h * x),
        &encode(h * w1),
        &w0.to_bytes(),
    ] {
        t.extend((part.len() as u64).to_le_bytes());
        t.extend(part);
    }
    let ke = sha(&[&t]);
    let conf = derive(&ke, None, b"ConfirmationKeys", 64);
    let shared = derive(&ke, None, b"SharedKey", 32);
    let part = |salt: &[u8], info: &[u8], n| derive(&shared, Some(salt), info, 32)[..n].to_vec();
    Ok(Exchange {
        confirm: hmac(&conf[..32], &y_bytes),
        expected: hmac(&conf[32..], &share),
        share,
        key: part(b"tp-kdf-salt-aes128-key", b"tp-kdf-info-aes128-key", 16),
        nonce: part(b"tp-kdf-salt-aes128-iv", b"tp-kdf-info-aes128-iv", 12),
    })
}
fn post(addr: SocketAddr, path: &str, kind: &str, body: &[u8]) -> Result<Vec<u8>> {
    let tcp = TcpStream::connect_timeout(&addr, ms(3000))?;
    tcp.set_read_timeout(Some(ms(6000)))?;
    tcp.set_write_timeout(Some(ms(3000)))?;
    // The camera signs its own certificate. The key exchange proves who it is.
    let tls = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .use_sni(false)
        .build()?;
    let mut s = tls
        .connect(&addr.ip().to_string(), tcp)
        .map_err(|e| anyhow::anyhow!("TLS: {e}"))?;
    let ip = addr.ip();
    let head = format!("POST {path} HTTP/1.1\r\nHost: {ip}\r\nReferer: https://{ip}\r\nrequestByApp: true\r\nUser-Agent: Tapo CameraClient Android\r\nAccept: {kind}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(&[head.as_bytes(), body].concat())?;
    let mut buf = Vec::new();
    let mut block = [0; 8192];
    loop {
        let n = match s.read(&mut block) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend(&block[..n]);
        ensure!(buf.len() < 2_000_000, "yanıt");
        if let Some((_, _, true)) = split(&buf) {
            break;
        }
    }
    let (head, body, _) = split(&buf).context("Kamera yanıt vermedi.")?;
    if !head.contains("transfer-encoding: chunked") {
        return Ok(body.to_vec());
    }
    let (mut rest, mut out) = (body, Vec::new());
    while let Some(i) = rest.windows(2).position(|v| v == b"\r\n") {
        let n = usize::from_str_radix(std::str::from_utf8(&rest[..i])?.trim(), 16)?;
        rest = &rest[i + 2..];
        if n == 0 || rest.len() < n + 2 {
            break;
        }
        out.extend(&rest[..n]);
        rest = &rest[n + 2..];
    }
    Ok(out)
}
/// Header in lower case, body, and whether the body is complete.
fn split(buf: &[u8]) -> Option<(String, &[u8], bool)> {
    let end = buf.windows(4).position(|x| x == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..end]).to_lowercase();
    let body = &buf[end + 4..];
    let size = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
    let full = size.map_or(body.ends_with(b"0\r\n\r\n"), |n| body.len() >= n);
    Some((head, body, full))
}
struct Open {
    stok: String,
    cipher: Ccm<Aes128, U16, U12>,
    nonce: Vec<u8>,
    seq: u32,
    until: Instant,
}
struct Client {
    addr: SocketAddr,
    pass: String,
    /// The form of the password that worked, so a new login wastes no attempt.
    form: Option<usize>,
    open: Option<Open>,
}
impl Client {
    fn new(addr: SocketAddr, pass: &str) -> Self {
        Self {
            addr,
            pass: pass.into(),
            form: None,
            open: None,
        }
    }
    fn stage(&self, params: Value) -> Result<Value> {
        let body = json!({"method":"login","params":params}).to_string();
        let raw = post(self.addr, "/", "application/json", body.as_bytes())?;
        let v: Value = serde_json::from_slice(&raw)?;
        let code = v["error_code"].as_i64().unwrap_or(0);
        if code == 0 && v["result"].is_object() {
            return Ok(v["result"].clone());
        }
        let wait = [&v["error_info"], &v["data"], &v["result"], &v["result"]["data"]]
            .iter()
            .find_map(|h| h["sec_left"].as_i64().filter(|&n| n > 0));
        if let Some(n) = wait {
            bail!("Kamera girişi kilitledi. {} dakika sonra yeniden dene.", n / 60 + 1);
        }
        if code == -40401 {
            let left = [&v["error_info"], &v["data"], &v["result"], &v["result"]["data"]]
                .iter()
                .find_map(|h| h["remainAttempts"].as_i64());
            return Err(Rejected(left).into());
        }
        bail!("Kamera girişi kabul etmedi ({code}).")
    }
    fn login(&mut self) -> Result<()> {
        ensure!(!self.pass.is_empty(), "TP-Link şifresi gerekli.");
        let info = self.stage(json!({"sub_method":"discover"})).unwrap_or_default();
        let user = if info["tpap"]["user_hash_type"] == 1 {
            hex(&sha(&[b"admin"])).to_uppercase()
        } else {
            hex(&<md5::Md5 as md5::Digest>::digest(b"admin"))
        };
        let forms = self.form.map_or(vec![0, 1], |f| vec![f, f]);
        let mut last = None;
        for (i, &form) in forms.iter().enumerate() {
            // Never use up the attempts that the user still needs.
            if last.as_ref().is_some_and(|e: &anyhow::Error| {
                matches!(e.downcast_ref(), Some(Rejected(Some(n))) if *n < 2)
            }) {
                break;
            }
            // Right after a session ends the camera may refuse the correct password once.
            if i > 0 && self.form.is_some() {
                thread::sleep(ms(2000));
            }
            match self.enter(&user, form) {
                Err(e) if e.is::<Rejected>() => last = Some(e),
                other => {
                    if other.is_ok() {
                        self.form = Some(form);
                    }
                    return other;
                }
            }
        }
        Err(last.unwrap())
    }
    fn enter(&mut self, user: &str, form: usize) -> Result<()> {
        let code = if form == 0 {
            hex(&sha(&[self.pass.as_bytes()])).to_uppercase()
        } else {
            hex(&<md5::Md5 as md5::Digest>::digest(&self.pass))
        };
        let random = rand::random::<[u8; 32]>();
        let reg = self.stage(json!({
            "sub_method":"pake_register","username":user,"user_random":B64.encode(random),
            "cipher_suites":[1],"encryption":["aes_128_ccm"],"passcode_type":"userpw"
        }))?;
        let cred = credential(&code, &reg["extra_crypt"])?;
        let secret = [rand::random::<[u8; 32]>(), rand::random()].concat();
        let x = exchange(&reg, &random, &cred, &secret)?;
        let res = self.stage(json!({
            "sub_method":"pake_share","user_share":B64.encode(&x.share),
            "user_confirm":B64.encode(&x.confirm)
        }))?;
        let proof = B64.decode(res["dev_confirm"].as_str().context("giriş")?)?;
        ensure!(proof == x.expected, "Karşıdaki cihaz kamera olduğunu kanıtlayamadı.");
        self.open = Some(Open {
            stok: res["stok"].as_str().context("giriş")?.into(),
            cipher: Ccm::new_from_slice(&x.key).ok().context("giriş")?,
            nonce: x.nonce,
            seq: res["start_seq"].as_u64().context("giriş")? as u32,
            until: Instant::now() + Duration::from_secs(res["expired"].as_u64().unwrap_or(3600)),
        });
        Ok(())
    }
    /// One encrypted request. `None` means that the session has ended.
    fn round(&mut self, payload: &[u8]) -> Result<Option<Value>> {
        let o = self.open.as_mut().context("oturum")?;
        let full = |n: &[u8], seq: u32| [&n[..8], &seq.to_be_bytes()].concat();
        let nonce = full(&o.nonce, o.seq);
        let sealed = o.cipher.encrypt(nonce.as_slice().into(), payload).ok().context("şifre")?;
        let body = [&o.seq.to_be_bytes()[..], &sealed].concat();
        o.seq = o.seq.wrapping_add(1);
        let raw = post(self.addr, &format!("/stok={}/ds", o.stok), "application/octet-stream", &body)?;
        if raw.first() == Some(&b'{') {
            let code = serde_json::from_slice::<Value>(&raw)?["error_code"].as_i64().unwrap_or(0);
            if matches!(code, -40401 | -40421) {
                return Ok(None);
            }
            bail!("Kamera isteği kabul etmedi ({code}).");
        }
        ensure!(raw.len() > 20, "yanıt");
        let nonce = full(&o.nonce, u32::from_be_bytes(raw[..4].try_into()?));
        let plain = o.cipher.decrypt(nonce.as_slice().into(), &raw[4..]).ok().context("yanıt")?;
        Ok(Some(serde_json::from_slice(&plain)?))
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let one = json!({"method":method,"params":params});
        let payload = json!({"method":"multipleRequest","params":{"requests":[one]}}).to_string();
        for _ in 0..2 {
            if self.open.as_ref().is_none_or(|o| Instant::now() >= o.until) {
                self.login()?;
            }
            match self.round(payload.as_bytes()) {
                Ok(Some(v)) => {
                    let r = &v["result"]["responses"][0];
                    let code = r["error_code"].as_i64().or(v["error_code"].as_i64());
                    ensure!(code.unwrap_or(0) == 0, "{method}: {}", code.unwrap_or(0));
                    return Ok(r["result"].clone());
                }
                Ok(None) => self.open = None,
                Err(e) => {
                    self.open = None;
                    return Err(e);
                }
            }
        }
        bail!("Kamera oturumu kapattı.")
    }
    fn night(&mut self) -> Result<u8> {
        // Firmware versions offer the same section under different names.
        let ask = json!({"image":{"name":"common"}});
        let v = self
            .call("getDayNightModeConfig", ask.clone())
            .or_else(|_| self.call("getLightFrequencyInfo", ask))?;
        let mode = v["image"]["common"]["inf_type"].as_str().context("Gece modu okunamadı.")?;
        Ok(NIGHT.iter().position(|m| *m == mode).unwrap_or(0) as u8)
    }
    fn set_night(&mut self, mode: u8) -> Result<()> {
        let mode = NIGHT[mode as usize % 3];
        self.call("setDayNightModeConfig", json!({"image":{"common":{"inf_type":mode}}}))
            .map(|_| ())
    }
    fn off(&mut self) -> Result<bool> {
        let v = self.call("getLensMaskConfig", json!({"lens_mask":{"name":["lens_mask_info"]}}))?;
        Ok(v["lens_mask"]["lens_mask_info"]["enabled"] == "on")
    }
    fn set_off(&mut self, off: bool) -> Result<()> {
        let v = if off { "on" } else { "off" };
        self.call("setLensMaskConfig", json!({"lens_mask":{"lens_mask_info":{"enabled":v}}}))
            .map(|_| ())
    }
    fn track(&mut self) -> Result<bool> {
        let v = self.call(
            "getTargetTrackConfig",
            json!({"target_track":{"name":["target_track_info"]}}),
        )?;
        Ok(v["target_track"]["target_track_info"]["enabled"] == "on")
    }
    fn set_track(&mut self, on: bool) -> Result<()> {
        let v = if on { "on" } else { "off" };
        self.call(
            "setTargetTrackConfig",
            json!({"target_track":{"target_track_info":{"enabled":v}}}),
        )
        .map(|_| ())
    }
}
const NIGHT: [&str; 3] = ["auto", "on", "off"];
/// What the window shows and asks for.
#[derive(Default)]
pub struct Cam {
    pub alive: bool,
    /// The login worked and the values below come from the camera.
    pub known: bool,
    pub rejected: bool,
    pub night: Option<u8>,
    pub off: bool,
    /// Built-in on-camera auto-tracking (runs on C211 hardware, 0% PC CPU).
    pub track: Option<bool>,
    pub want_night: Option<u8>,
    pub want_off: Option<bool>,
    pub want_track: Option<bool>,
    /// A change is on its way to the camera.
    pub busy: bool,
    /// When the camera was switched on. It needs some seconds until it sends a picture.
    pub woke: Option<Instant>,
    pub msg: String,
}
fn port(ip: Ipv4Addr) -> SocketAddr {
    (ip, 443).into()
}
/// Reads the settings and keeps them up to date. `open` first switches the camera on.
pub fn start(ip: Ipv4Addr, pass: String, open: bool, sh: Shared) {
    {
        let mut s = sh.lock().unwrap();
        if s.desk.cam.alive {
            return;
        }
        s.desk.cam = Cam {
            alive: true,
            want_off: open.then_some(false),
            msg: "Kamera ayarları okunuyor…".into(),
            ..Default::default()
        };
    }
    thread::spawn(move || {
        serve(Client::new(port(ip), &pass), &sh);
        let mut s = sh.lock().unwrap();
        s.desk.cam.alive = false;
        s.desk.cam.busy = false;
    });
}
fn serve(mut c: Client, sh: &Shared) {
    let mut read: Option<Instant> = None;
    loop {
        let (night, off, track) = {
            let mut s = sh.lock().unwrap();
            if !s.run {
                return;
            }
            let cam = &mut s.desk.cam;
            let want = (cam.want_night.take(), cam.want_off.take(), cam.want_track.take());
            cam.busy = want != (None, None, None);
            want
        };
        // Changes made in the Tapo app show up within a minute.
        if night.is_none()
            && off.is_none()
            && track.is_none()
            && read.is_some_and(|t| t.elapsed() < ms(60_000))
        {
            thread::sleep(ms(100));
            continue;
        }
        read = Some(Instant::now());
        let mut woke = false;
        let mut work = || -> Result<(Option<u8>, bool, Option<bool>)> {
            if let Some(v) = night {
                c.set_night(v)?;
            }
            if let Some(v) = track {
                c.set_track(v)?;
            }
            if let Some(v) = off {
                if c.off()? != v {
                    c.set_off(v)?;
                    woke = !v;
                }
            }
            // In this order a refused password is tried only once.
            let off = c.off()?;
            Ok((c.night().ok(), off, c.track().ok()))
        };
        let res = work();
        let mut s = sh.lock().unwrap();
        s.desk.cam.busy = false;
        if woke {
            s.desk.cam.woke = Some(Instant::now());
        }
        match res {
            Ok((night, off, track)) => {
                let cam = &mut s.desk.cam;
                (cam.night, cam.off, cam.track, cam.known) = (night, off, track, true);
                cam.msg.clear();
                if off {
                    s.stop_follow();
                }
            }
            Err(e) => {
                s.desk.cam.msg = e.to_string();
                if e.is::<Rejected>() {
                    s.desk.cam.known = false;
                    s.desk.cam.rejected = true;
                    return;
                }
                // A locked login only gets longer with more attempts.
                if !s.desk.cam.known {
                    return;
                }
            }
        }
    }
}
#[test]
fn shadow_vectors() {
    for (key, prefix, want) in [
        ("Hello world!", "$5$saltstring", "$5$saltstring$5B8vYYiY.CVt1RlTTf8KbXBH3hsxY/GNooZaBBGWEc5"),
        ("Hello world!", "$5$rounds=10000$saltstringsaltstring", "$5$rounds=10000$saltstringsaltst$3xv.VbSHBb41AL9AvLeujZkZRBAwqFMz2.opqey6IcA"),
        ("This is just a test", "$5$rounds=5000$toolongsaltstring", "$5$rounds=5000$toolongsaltstrin$Un/5jzAHMgOGZ5.mWJpuVolil07guHPvOW8mGRcvxa5"),
    ] {
        assert_eq!(shadow(key, prefix).unwrap(), want);
    }
}
/// Talks to a simulated camera at the address in KADRAJ_SAHTE_KAMERA.
#[test]
#[ignore = "Needs a simulated camera"]
fn fake_camera() {
    let addr: SocketAddr = std::env::var("KADRAJ_SAHTE_KAMERA").unwrap().parse().unwrap();
    let mut c = Client::new(addr, "sahte şifre");
    assert_eq!(c.night().unwrap(), 0);
    c.set_night(1).unwrap();
    assert_eq!(c.night().unwrap(), 1);
    c.set_off(true).unwrap();
    assert!(c.off().unwrap());
    // A lost session is opened again without a visible error.
    c.open.as_mut().unwrap().stok = "eski".into();
    assert!(c.off().unwrap());
    // The background thread switches it on when connecting and off when leaving.
    let sh = Shared::default();
    {
        let mut s = sh.lock().unwrap();
        s.run = true;
        s.desk.cam.want_off = Some(false);
    }
    let sh2 = sh.clone();
    let worker = thread::spawn(move || serve(Client::new(addr, "sahte şifre"), &sh2));
    for off in [false, true] {
        let begin = Instant::now();
        loop {
            let mut s = sh.lock().unwrap();
            let cam = &mut s.desk.cam;
            if cam.known && !cam.busy && cam.want_off.is_none() {
                assert_eq!((cam.off, cam.woke.is_some()), (off, true), "{}", cam.msg);
                cam.want_off = Some(true);
                break;
            }
            assert!(begin.elapsed() < ms(9000), "{}", cam.msg);
            drop(s);
            thread::sleep(ms(20));
        }
    }
    sh.lock().unwrap().run = false;
    worker.join().unwrap();
    assert!(c.off().unwrap());
    let e = Client::new(addr, "yanlış").night().unwrap_err();
    assert!(e.is::<Rejected>(), "{e}");
}
