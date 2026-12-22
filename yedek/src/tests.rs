use super::*;
#[test]
fn models() {
    let mut rgb = vec![128; SIZE];
    rgb[..W * H].fill(16);
    for mode in [1, 2] {
        let mut m = track::model(mode).unwrap();
        assert!(track::detect(&mut m, mode, &rgb, None).unwrap().is_none());
    }
}
#[test]
fn nv12() {
    let mut data = vec![128; SIZE];
    data[..W * H].fill(235);
    assert_eq!(video::pixel(&data, 0, 0), [255; 3]);
    data[0] = 16;
    assert_eq!(video::pixel(&data, 0, 0), [0; 3]);
}
#[test]
fn zoom() {
    let mut data = vec![0; SIZE];
    data[W * H..].fill(128);
    data[H / 4 * W + W / 4] = 77;
    let mut output = vec![0; SIZE];
    video::crop(&data, &mut output, 2., (0.5, 0.5));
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
    for _ in 0..100 {
        thread::sleep(ms(60));
        let mut g = s.lock().unwrap();
        assert!(g.run, "{}", g.message);
        if let Some(f) = &g.frame {
            assert_eq!(f.len(), SIZE);
            assert!(f[..W * H].iter().any(|&v| v > 100));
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
        frame: Some(Arc::new(vec![])),
        command: Some((0.5, 0.)),
        ..Default::default()
    }));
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
    for (action,path,reply) in [
 ("GetCapabilities","device_service","<r><Media><XAddr>http://127.0.0.1:2020/onvif/video</XAddr></Media><PTZ><XAddr>http://127.0.0.1:2020/onvif/motor</XAddr></PTZ></r>"),
 ("GetProfiles","video","<r><Profiles token=\"main\"/></r>"),
 ("ContinuousMove","motor","<r/>"),("Stop","motor","<r/>")]{
 let mut sock=loop{if let Ok((s,_))=server.accept(){break s;}assert!(start.elapsed()<ms(4500));thread::sleep(ms(10));};
 sock.set_nonblocking(false).unwrap();sock.set_read_timeout(Some(ms(1200))).unwrap();
 let mut req=String::new();
 while !req.contains("</s:Envelope>"){let mut buf=[0;4096];let n=sock.read(&mut buf).unwrap();assert!(n>0);req.push_str(std::str::from_utf8(&buf[..n]).unwrap());}
 assert!(req.contains(&format!("POST /onvif/{path} ")));assert!(req.contains(action));assert!(!req.contains("test_secret"));
 if path=="motor"{assert!(req.contains(">main<"));}
 write!(sock,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",reply.len()).unwrap();
 }
    shared.lock().unwrap().run = false;
}
