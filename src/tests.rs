use super::*;
#[test]
fn models() {
    let rgb = video::Pic::blank();
    for mode in [1, 2] {
        let mut m = track::model(mode).unwrap();
        assert!(track::detect(&mut m, mode, &rgb, None).unwrap().is_none());
    }
}
#[test]
fn nv12() {
    let mut data = vec![128; SIZE];
    data[..W * H].fill(235);
    let at = |d: &Vec<u8>| video::Pic::new(W, H, d.clone()).pixel(0, 0);
    assert_eq!(at(&data), [255; 3]);
    data[0] = 16;
    assert_eq!(at(&data), [0; 3]);
}
#[test]
fn zoom() {
    let mut data = vec![0; SIZE];
    data[W * H..].fill(128);
    data[H / 4 * W + W / 4] = 77;
    let mut output = vec![0; SIZE];
    video::crop(&video::Pic::new(W, H, data), &mut output, 2., (0.5, 0.5));
    assert_eq!(output[0], 77);
    assert!(output[W * H..].iter().all(|&v| v == 128));
}
#[test]
fn preview() {
    let s = Arc::new(Mutex::new(State {
        run: true,
        zoom: 1.5,
        ..Default::default()
    }));
    video::start(
        Camera {
            ip: Ipv4Addr::LOCALHOST,
            user: "demo".into(),
            pass: "demo".into(),
            stream: 1,
            demo: std::env::var_os("KADRAJ_LOCAL_TEST").is_none(),
        },
        s.clone(),
        egui::Context::default(),
    );
    // FFmpeg alone can need several seconds to start on a busy PC.
    for _ in 0..250 {
        thread::sleep(ms(60));
        let mut g = s.lock().unwrap();
        assert!(g.run, "{}", g.message);
        if let Some(f) = &g.frame {
            assert_eq!(f.data.len(), SIZE);
            assert!(f.data[..W * H].iter().any(|&v| v > 100));
            g.run = false;
            return;
        }
    }
    panic!("timeout");
}
#[test]
fn output() {
    let mut dev = obs::CameraOut::open().unwrap();
    assert!(obs::CameraOut::open().is_none());
    dev.write(&vec![123; SIZE]);
}
#[test]
fn ui() {
    let ctx = egui::Context::default();
    let mut app = ui::App::new(&ctx);
    let out = ctx.run(Default::default(), |cx| {
        egui::CentralPanel::default().show(cx, |ui| {
            app.onboard(ui);
            app.setup(ui);
            app.studio(ui);
        });
    });
    assert!(!out.shapes.is_empty());
    drop(app);
}

#[test]
fn onvif_loopback() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let server = TcpListener::bind("127.0.0.1:2020").unwrap();
    let shared = Arc::new(Mutex::new(State {
        run: true,
        frame: Some(video::Pic::blank()),
        command: Some((0.5, 0.)),
        mode: 1,
        ..Default::default()
    }));
    shared.lock().unwrap().desk.lib.clock = true;
    ptz::start(
        Camera {
            ip: Ipv4Addr::LOCALHOST,
            user: "lab".into(),
            pass: "test_secret".into(),
            stream: 1,
            demo: false,
        },
        shared.clone(),
    );
    server.set_nonblocking(true).unwrap();
    let start = Instant::now();
    let time = |year: u32| {
        format!("<r><UTCDateTime><Time><Hour>7</Hour><Minute>5</Minute><Second>9</Second></Time><Date><Year>{year}</Year><Month>1</Month><Day>2</Day></Date></UTCDateTime></r>")
    };
    let (first, second) = (time(2024), time(2023));
    let paths = r#"<r><Media><XAddr>http://127.0.0.1:2020/onvif/video</XAddr></Media><PTZ><XAddr>http://127.0.0.1:2020/onvif/motor</XAddr></PTZ></r>"#;
    let main = r#"<r><Profiles token="main"/></r>"#;
    let denied = "<x:Envelope xmlns:x=\"y\"><x:Fault><x:Value>ter:NotAuthorized</x:Value></x:Fault></x:Envelope>";
    let args = "<x:Envelope xmlns:x=\"y\"><x:Fault><x:Value>ter:InvalidArgVal</x:Value></x:Fault></x:Envelope>";
    let angle = "<r><Position><PanTilt x=\"0.25\" y=\"-0.5\"/></Position></r>";
    let timed = "PT1S";
    let (pan, both) = ("</t:PanTilt></t:Stop>", "<t:Zoom>true</t:Zoom></t:Stop>");
    let (clock, caps, prof) = ("GetSystemDateAndTime", "GetCapabilities", "GetProfiles");
    // Each line: camera year, expected text, path, reply. "true" presses an arrow afterwards.
    for (year, want, path, reply, next) in [
        (2024, clock, "device_service", first.as_str(), false),
        (2024, caps, "device_service", paths, false),
        (2024, prof, "video", main, false),
        (2024, "GetStatus", "motor", "<r/>", false),
        (2024, timed, "motor", "<r/>", false),
        (2024, pan, "motor", "<r/>", true),
        // The camera restarted with another clock. The app reads it again and repeats the move.
        (2024, timed, "motor", denied, false),
        (2023, clock, "device_service", second.as_str(), false),
        (2023, caps, "device_service", paths, false),
        (2023, prof, "video", main, false),
        (2023, timed, "motor", "<r/>", false),
        (2023, pan, "motor", "<r/>", true),
        // The camera drops a request without an answer, then refuses a Stop form.
        (2023, timed, "motor", "", false),
        (2023, timed, "motor", "<r/>", false),
        (2023, pan, "motor", args, false),
        (2023, both, "motor", "<r/>", true),
        // The working form is kept.
        (2023, timed, "motor", "<r/>", false),
        (2023, both, "motor", "<r/>", true),
        // Nothing is accepted. The reason must reach the user.
        (2023, timed, "motor", args, false),
        (2023, "RelativeMove", "motor", args, false),
        (2023, both, "motor", "<r/>", false),
    ] {
        let mut sock = loop {
            if let Ok((s, _)) = server.accept() {
                break s;
            }
            assert!(start.elapsed() < ms(15000), "{want}");
            thread::sleep(ms(10));
        };
        sock.set_nonblocking(false).unwrap();
        sock.set_read_timeout(Some(ms(1200))).unwrap();
        // Like the camera: one read must hold the whole request, and it must fit one packet.
        let mut buf = [0; 4096];
        let n = sock.read(&mut buf).unwrap();
        let req = std::str::from_utf8(&buf[..n]).unwrap().to_owned();
        assert!(req.ends_with("</s:Envelope>"), "{req}");
        assert!(n <= 1360, "{want}: {n}");
        assert!(req.contains(&format!("POST /onvif/{path} ")), "{req}");
        assert!(req.contains(want), "{want}: {req}");
        assert!(!req.contains("test_secret"));
        // The camera clock is read without a login and then used in every login.
        assert_eq!(req.contains("UsernameToken"), want != clock);
        let stamp = format!("<u:Created>{year}-01-02T07:05:");
        assert_eq!(req.contains(&stamp), want != clock);
        if path == "motor" {
            assert!(req.contains(">main<"));
        }
        if reply.is_empty() {
            // Closed without a single byte, as the C211 does.
        } else {
            let status = if reply.contains("Fault") { "400 Bad Request" } else { "200 OK" };
            write!(sock, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{reply}", reply.len())
                .unwrap();
        }
        drop(sock);
        if next {
            thread::sleep(ms(150));
            let mut s = shared.lock().unwrap();
            assert_eq!(s.ptz, "ONVIF hazır");
            assert_eq!(s.mode, 1);
            s.command = Some((0., 0.5));
        }
    }
    thread::sleep(ms(300));
    let mut s = shared.lock().unwrap();
    assert!(s.ptz.contains("InvalidArgVal"), "{}", s.ptz);
    // A single failure keeps tracking on.
    assert_eq!(s.mode, 1);
    assert!(!s.precise);
    // A held arrow keeps the motor running until it is released.
    s.command = Some((0.5, 0.));
    s.hold = Some(((0.5, 0.), Instant::now()));
    drop(s);
    let sh = shared.clone();
    thread::spawn(move || {
        for _ in 0..30 {
            thread::sleep(ms(50));
            let mut s = sh.lock().unwrap();
            s.hold = Some(((0.5, 0.), Instant::now()));
        }
        sh.lock().unwrap().hold = None;
    });
    let begin = Instant::now();
    let mut moves = 0;
    loop {
        let Ok((mut sock, _)) = server.accept() else {
            assert!(begin.elapsed() < ms(5000));
            thread::sleep(ms(5));
            continue;
        };
        sock.set_nonblocking(false).unwrap();
        let mut req = String::new();
        while !req.contains("</s:Envelope>") {
            let mut buf = [0; 4096];
            let n = sock.read(&mut buf).unwrap();
            req.push_str(std::str::from_utf8(&buf[..n]).unwrap());
        }
        write!(sock, "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n<r/>").unwrap();
        if req.contains("</t:Stop>") {
            break;
        }
        moves += 1;
    }
    let took = begin.elapsed();
    assert!(took > ms(1400) && took < ms(2200), "{took:?}");
    assert_eq!(moves, 3, "the one second limit must be renewed while held");
    // Tracking without the angle asks for it again and returns to the precise mode.
    {
        let mut s = shared.lock().unwrap();
        s.precise = false;
        s.motor = true;
        assert!(s.stepped() && !s.following());
    }
    let begin = Instant::now();
    while !shared.lock().unwrap().precise {
        assert!(begin.elapsed() < ms(3000), "the angle was not read again");
        let Ok((mut sock, _)) = server.accept() else {
            thread::sleep(ms(5));
            continue;
        };
        sock.set_nonblocking(false).unwrap();
        let mut buf = [0; 4096];
        let n = sock.read(&mut buf).unwrap();
        assert!(std::str::from_utf8(&buf[..n]).unwrap().contains("GetStatus"));
        write!(sock, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{angle}", angle.len()).unwrap();
    }
    assert!(shared.lock().unwrap().following());
    // Answers one request after another and returns the first one that is not GetStatus.
    let next = |limit: u64| -> Option<String> {
        let begin = Instant::now();
        while begin.elapsed() < ms(limit) {
            let Ok((mut sock, _)) = server.accept() else {
                thread::sleep(ms(3));
                continue;
            };
            sock.set_nonblocking(false).unwrap();
            let mut buf = [0; 4096];
            let n = sock.read(&mut buf).unwrap();
            let req = std::str::from_utf8(&buf[..n]).unwrap().to_owned();
            assert!(n <= 1360, "{n}");
            write!(sock, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{angle}", angle.len()).unwrap();
            if !req.contains("GetStatus") {
                return Some(req);
            }
        }
        None
    };
    // An arrow now asks for an angle: a small step to the right from x 0.25.
    {
        let mut s = shared.lock().unwrap();
        s.stop_follow();
        s.desk.lib.step = 100;
        s.command = Some((0.5, 0.));
    }
    let req = loop {
        let r = next(2000).unwrap();
        if r.contains("AbsoluteMove") {
            break r;
        }
        assert!(r.contains("Stop"), "{r}");
    };
    assert!(req.contains(r#"x="0.2280" y="-0.5000""#), "{req}");
    assert!(next(900).is_none(), "a short press needs no Stop");
    // Held: on to the end of the range, then Stop on release.
    {
        let mut s = shared.lock().unwrap();
        s.command = Some((0., 0.5));
        s.hold = Some(((0., 0.5), Instant::now()));
    }
    let sh = shared.clone();
    thread::spawn(move || {
        for _ in 0..30 {
            thread::sleep(ms(20));
            sh.lock().unwrap().hold = Some(((0., 0.5), Instant::now()));
        }
        sh.lock().unwrap().hold = None;
    });
    assert!(next(2000).unwrap().contains(r#"x="0.2500" y="-0.4300""#));
    assert!(next(2000).unwrap().contains(r#"x="0.2500" y="1.0000""#));
    assert!(next(2000).unwrap().contains("</t:Stop>"));
    // Save the angle, choose it as the waiting position and return there when idle.
    shared.lock().unwrap().desk.add = Some(" Masa ".into());
    assert!(next(300).is_none());
    {
        let mut s = shared.lock().unwrap();
        assert_eq!(s.desk.lib.spots[0].name, "Masa");
        assert_eq!(s.desk.lib.spots[0].at, (0.25, -0.5));
        s.desk.lib.spots[0].at = (0.6, 0.);
        s.go_home();
        assert!(s.desk.go.is_none(), "no waiting position is chosen yet");
        s.desk.lib.home = Some(0);
        s.desk.lib.idle = 60;
        s.desk.used = Some(Instant::now());
    }
    assert!(next(300).is_none());
    shared.lock().unwrap().desk.used = Instant::now().checked_sub(ms(61_000));
    assert!(next(2000).unwrap().contains(r#"x="0.6000" y="0.0000""#));
    assert!(next(400).is_none(), "it returns only once");
    // The date is removed only when asked.
    shared.lock().unwrap().desk.lib.clock = false;
    assert!(next(2000).unwrap().contains("GetOSDs"));
    // Closing the connection also turns to the waiting position.
    {
        let mut s = shared.lock().unwrap();
        s.desk.lib.home_exit = true;
        s.run = false;
    }
    assert!(next(2000).unwrap().contains(r#"x="0.6000" y="0.0000""#));
    thread::sleep(ms(100));
    assert!(!shared.lock().unwrap().desk.motor_live);
    // A new connection turns to the chosen first position, even if the camera answers late, but
    // not after the user has done something.
    for touched in [false, true] {
        let shared = Arc::new(Mutex::new(State {
            run: true,
            frame: Some(video::Pic::blank()),
            ..Default::default()
        }));
        {
            let mut s = shared.lock().unwrap();
            s.desk.lib.clock = true;
            s.desk.lib.spots.push(studio::Spot {
                name: "Kapı".into(),
                at: (-0.4, 0.1),
            });
            s.desk.lib.start = Some(0);
        }
        ptz::start(
            Camera {
                ip: Ipv4Addr::LOCALHOST,
                user: "lab".into(),
                pass: "test_secret".into(),
                stream: 1,
                demo: false,
            },
            shared.clone(),
        );
        let begin = Instant::now();
        let (mut refused, mut turned) = (0, 0);
        while begin.elapsed() < ms(if touched { 1500 } else { 9000 }) && turned == 0 {
            let Ok((mut sock, _)) = server.accept() else {
                thread::sleep(ms(3));
                continue;
            };
            sock.set_nonblocking(false).unwrap();
            let mut buf = [0; 4096];
            let n = sock.read(&mut buf).unwrap();
            let req = std::str::from_utf8(&buf[..n]).unwrap();
            let reply = if req.contains(clock) {
                second.as_str()
            } else if req.contains(caps) {
                paths
            } else if req.contains(prof) {
                main
            } else if req.contains("GetStatus") && refused < 1 && !touched {
                refused += 1;
                "<r/>"
            } else {
                angle
            };
            write!(sock, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
            if req.contains(prof) && touched {
                shared.lock().unwrap().desk.used = Some(Instant::now());
            }
            if req.contains("AbsoluteMove") {
                assert!(req.contains(r#"x="-0.4000" y="0.1000""#), "{req}");
                turned += 1;
            }
        }
        assert_eq!((refused, turned), if touched { (0, 0) } else { (1, 1) });
        shared.lock().unwrap().run = false;
        thread::sleep(ms(100));
    }
    // Leaving in order: turn, arrive, switch off, disconnect. Then once more with a camera that
    // refuses to switch off, and once ended by the user on the way.
    // The fourth only switches the camera off and stays connected.
    for case in 0..4 {
        let shared = Arc::new(Mutex::new(State {
            run: true,
            frame: Some(video::Pic::blank()),
            ..Default::default()
        }));
        {
            let mut s = shared.lock().unwrap();
            s.desk.lib.clock = true;
            s.desk.lib.spots.push(studio::Spot {
                name: "Duvar".into(),
                at: (-1., -0.2),
            });
            s.desk.lib.home = Some(0);
            s.desk.lib.home_exit = true;
            (s.desk.cam.alive, s.desk.cam.known) = (true, true);
        }
        ptz::start(
            Camera {
                ip: Ipv4Addr::LOCALHOST,
                user: "lab".into(),
                pass: "test_secret".into(),
                stream: 1,
                demo: false,
            },
            shared.clone(),
        );
        let begin = Instant::now();
        let (mut asked, mut turns, mut moving) = (false, 0, 0);
        let mut off_at = None;
        loop {
            assert!(begin.elapsed() < ms(9000), "leaving takes too long");
            {
                let mut s = shared.lock().unwrap();
                if s.precise && !asked {
                    asked = true;
                    drop(s);
                    leave::start(shared.clone(), egui::Context::default(), case != 3);
                    keys::act(&mut shared.lock().unwrap(), 0);
                    continue;
                }
                assert!(s.command.is_none(), "keys must not disturb the way out");
                if let Some(v) = s.desk.cam.want_off.take() {
                    assert!(v && s.run);
                    off_at = Some(moving);
                    s.desk.cam.off = case != 1;
                }
                if case == 2 && moving == 2 {
                    s.run = false;
                }
                if case == 3 && s.run && off_at.is_some() && s.desk.leaving.is_none() {
                    assert!(s.desk.cam.off && !s.desk.ending, "only the camera is switched off");
                    s.run = false;
                }
                if asked && !s.run && !s.desk.motor_live {
                    break;
                }
            }
            let Ok((mut sock, _)) = server.accept() else {
                thread::sleep(ms(3));
                continue;
            };
            sock.set_nonblocking(false).unwrap();
            let mut buf = [0; 4096];
            let n = sock.read(&mut buf).unwrap();
            let req = std::str::from_utf8(&buf[..n]).unwrap();
            let here;
            let reply = if req.contains(clock) {
                second.as_str()
            } else if req.contains(caps) {
                paths
            } else if req.contains(prof) {
                main
            } else if req.contains("GetStatus") {
                moving += (turns > 0) as i32;
                let x = (0.2 - 0.3 * moving as f32).max(-1.);
                here = format!("<r><Position><PanTilt x=\"{x}\" y=\"-0.2\"/></Position></r>");
                here.as_str()
            } else {
                assert!(req.contains(r#"x="-1.0000" y="-0.2000""#), "{req}");
                turns += 1;
                "<r/>"
            };
            write!(sock, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
        }
        let s = shared.lock().unwrap();
        assert_eq!(turns, 1, "one turn, and no second one at the end");
        // Four reports on the way. The camera is switched off only at the fourth.
        assert_eq!(off_at, (case != 2).then_some(4));
        assert_eq!(s.desk.failed, case == 1);
        assert_eq!(s.message.contains("hâlâ açık"), case == 1, "{}", s.message);
    }
}

/// Uses the saved account and address. Run it only while no other program moves the camera.
#[test]
#[ignore = "Moves the real camera a little"]
fn real_camera() {
    let cfg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(file("ayarlar.json")).unwrap()).unwrap();
    let a = account::Account::load().unwrap();
    let sh = Arc::new(Mutex::new(State {
        run: true,
        frame: Some(video::Pic::blank()),
        ..Default::default()
    }));
    let c = Camera {
        ip: cfg["ip"].as_str().unwrap().parse().unwrap(),
        user: a.user,
        pass: a.pass,
        stream: 1,
        demo: false,
    };
    ptz::start(c, sh.clone());
    let angle = || {
        sh.lock().unwrap().desk.add = Some("x".into());
        for _ in 0..200 {
            thread::sleep(ms(10));
            if let Some(p) = sh.lock().unwrap().desk.lib.spots.pop() {
                return p.at;
            }
        }
        panic!("no angle");
    };
    thread::sleep(ms(2500));
    assert!(sh.lock().unwrap().precise);
    let home = angle();
    let press = |i: usize, hold: u64| {
        let begin = Instant::now();
        sh.lock().unwrap().command = Some(keys::ARROWS[i]);
        while begin.elapsed() < ms(hold) {
            sh.lock().unwrap().hold = Some((keys::ARROWS[i], Instant::now()));
            thread::sleep(ms(10));
        }
        sh.lock().unwrap().hold = None;
        thread::sleep(ms(900));
        let p = angle();
        eprintln!("{} {hold} ms: {:.3} {:.3}", keys::LABELS[i], p.0 - home.0, p.1 - home.1);
        p
    };
    let p = press(1, 80);
    assert!((home.0 - p.0 - 0.031).abs() < 0.012, "{p:?}");
    let p = press(0, 80);
    assert!((home.0 - p.0).abs() < 0.012, "{p:?}");
    let p = press(0, 900);
    assert!((0.08..0.3).contains(&(p.0 - home.0)), "{p:?}");
    sh.lock().unwrap().visit(home);
    thread::sleep(ms(1800));
    let p = angle();
    eprintln!("geri: {:.3} {:.3}", p.0 - home.0, p.1 - home.1);
    assert!((p.0 - home.0).abs() < 0.012 && (p.1 - home.1).abs() < 0.02);
    sh.lock().unwrap().run = false;
    thread::sleep(ms(300));
}
