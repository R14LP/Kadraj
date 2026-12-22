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
fn call(c: &Camera, path: &str, service: &str, action: &str, body: &str) -> Result<String> {
    let nonce = rand::random::<[u8; 16]>();
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let digest = B64.encode(
        Sha1::new()
            .chain_update(nonce)
            .chain_update(&now)
            .chain_update(&c.pass)
            .finalize(),
    );
    let ns = format!("http://www.onvif.org/{service}/wsdl");
    let msg = format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:t="{ns}" xmlns:tt="http://www.onvif.org/ver10/schema" xmlns:w="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" xmlns:u="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><s:Header><w:Security s:mustUnderstand="1"><w:UsernameToken><w:Username>{}</w:Username><w:Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</w:Password><w:Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</w:Nonce><u:Created>{now}</u:Created></w:UsernameToken></w:Security></s:Header><s:Body><t:{action}>{body}</t:{action}></s:Body></s:Envelope>"#,
        escape(&c.user),
        B64.encode(nonce)
    );
    let mut auth = String::new();
    for _ in 0..2 {
        let mut sock = TcpStream::connect_timeout(&(c.ip, 2020).into(), ms(1200))?;
        sock.set_read_timeout(Some(ms(1400)))?;
        sock.set_write_timeout(Some(ms(1000)))?;
        write!(sock,"POST {path} HTTP/1.1\r\nHost: {}:2020\r\nConnection: close\r\n{auth}Content-Type: application/soap+xml; charset=utf-8; action=\"{ns}/{action}\"\r\nContent-Length: {}\r\n\r\n{msg}",c.ip,msg.len())?;
        let mut buf = Vec::new();
        let mut block = [0; 8192];
        loop {
            let n = sock.read(&mut block)?;
            if n == 0 {
                break;
            }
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
        let text = String::from_utf8_lossy(&buf);
        let (head, xml) = text.split_once("\r\n\r\n").context("HTTP")?;
        if head.contains(" 401 ") {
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
        ensure!(head.contains(" 200 ") && !xml.contains(":Fault"));
        if head.to_lowercase().contains("transfer-encoding: chunked") {
            let mut rest = xml.as_bytes();
            let mut decoded = Vec::new();
            loop {
                let i = rest
                    .windows(2)
                    .position(|v| v == b"\r\n")
                    .context("chunk")?;
                let n = usize::from_str_radix(std::str::from_utf8(&rest[..i])?, 16)?;
                if n == 0 {
                    break;
                }
                rest = &rest[i + 2..];
                ensure!(n <= rest.len().saturating_sub(2));
                decoded.extend_from_slice(&rest[..n]);
                rest = &rest[n + 2..];
            }
            return Ok(String::from_utf8(decoded)?);
        }
        return Ok(xml.to_owned());
    }
    anyhow::bail!("ONVIF")
}
fn discover(c: &Camera) -> Result<(String, String)> {
    let info = call(
        c,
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
    Ok((path("PTZ", "/onvif/ptz_service"), escape(token)))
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
        let mut profile = discover(&c).ok();
        sh.lock().unwrap().ptz = if profile.is_some() {
            "ONVIF hazır"
        } else {
            "ONVIF yanıt vermedi. Oklarla tekrar dene."
        };
        loop {
            thread::sleep(ms(25));
            let (dir, refresh, goto, stop, step, fx, fy) = {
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
                    s.desk.lib.flip_x,
                    s.desk.lib.flip_y,
                )
            };
            if dir.is_none() && !refresh && goto.is_none() && !stop {
                continue;
            }
            if profile.is_none() {
                profile = discover(&c).ok();
            }
            let Some((path, token)) = &profile else {
                sh.lock().unwrap().ptz = "Hesabı ve 2020 portunu kontrol et.";
                continue;
            };
            if !sh.lock().unwrap().run {
                return;
            }
            let prefix = format!("<t:ProfileToken>{token}</t:ProfileToken>");
            let send = |a, b: &str| call(&c, path, "ver20/ptz", a, &format!("{prefix}{b}"));
            if stop {
                let _ = send("Stop", "<t:PanTilt>true</t:PanTilt>");
                continue;
            }
            if refresh {
                let list = send("GetPresets", "").and_then(|xml| positions(&xml));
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
            {
                let s = sh.lock().unwrap();
                if s.desk.privacy || s.desk.frozen.is_some() || s.desk.stop {
                    continue;
                }
            }
            if let Some(t) = goto {
                let ok = send("GotoPreset", &format!("<t:PresetToken>{t}</t:PresetToken>")).is_ok();
                sh.lock().unwrap().notify(if ok {
                    "Konum komutu gönderildi"
                } else {
                    "Konuma gidilemedi"
                });
                continue;
            }
            let Some((x, y)) = dir else {
                continue;
            };
            let x = if fx { -x } else { x };
            let y = if fy { -y } else { y };
            let moved = send(
                "ContinuousMove",
                &format!(
                    r#"<t:Velocity><tt:PanTilt x="{x}" y="{y}"/></t:Velocity><t:Timeout>PT1S</t:Timeout>"#
                ),
            );
            for _ in 0..step / 10 {
                thread::sleep(ms(10));
                let s = sh.lock().unwrap();
                if !s.run || s.desk.stop || s.desk.privacy {
                    break;
                }
            }
            let stop = || send("Stop", "<t:PanTilt>true</t:PanTilt>");
            let ok = stop().or_else(|_| stop()).is_ok();
            let mut s = sh.lock().unwrap();
            s.ptz = if moved.is_ok() && ok {
                "ONVIF hazır"
            } else {
                s.mode = 0;
                s.target = None;
                "Hareket başarısız. Takip kapatıldı."
            };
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
