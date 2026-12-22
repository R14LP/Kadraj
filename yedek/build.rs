use std::f32::consts::TAU;
use std::{fs, path::PathBuf, process::Command};
fn lens(n: usize) -> Vec<u8> {
    let mut rgba = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let mut sum = [0.; 4];
            for a in 0..3 {
                for b in 0..3 {
                    let x = (i as f32 + (a as f32 + 0.5) / 3.) * 2. / n as f32 - 1.;
                    let y = (j as f32 + (b as f32 + 0.5) / 3.) * 2. / n as f32 - 1.;
                    let r = x.hypot(y);
                    if r > 0.995 {
                        continue;
                    }
                    let t = y.atan2(x);
                    let shine = ((t + 2.3).cos() * 0.5 + 0.5).powi(4);
                    let metal = |f: f32| [f * 0.88, f, f * 0.94];
                    let neon = |f: f32| [f * 0.49, f, f * 0.24];
                    let mut c = if r > 0.977 {
                        metal(50. + 125. * shine)
                    } else if r > 0.915 {
                        metal(20. + shine * 30. + (t * 120.).cos() * 8.)
                    } else if r > 0.89 {
                        metal(85. + 80. * shine)
                    } else if r > 0.84 {
                        metal(13.)
                    } else if r > 0.79 {
                        neon(220. + shine * 35.)
                    } else if r > 0.72 {
                        metal(11. + 30. * shine)
                    } else if r > 0.704 {
                        metal(80.)
                    } else {
                        let blade =
                            (t + (0.29 / r.max(0.29)).acos()).rem_euclid(TAU / 8.) * 8. / TAU;
                        if r * (t.rem_euclid(TAU / 8.) - TAU / 16.).cos() > 0.29 {
                            let v = (1. - blade).powf(1.7) * (0.8 + shine * 0.3);
                            if blade > 0.965 {
                                metal(6.)
                            } else {
                                [17. + 52. * v, 31. + 123. * v, 24. + 41. * v]
                            }
                        } else {
                            [4., 10. + r * 22., 9. + r * 21.]
                        }
                    };
                    if r < 0.705 {
                        let glow = |u: f32, v: f32, k: f32| {
                            (-((x - u).powi(2) + (y - v).powi(2)) * k).exp()
                        };
                        let p = glow(-0.28, -0.34, 25.) * 0.35
                            + glow(-0.24, -0.34, 480.) * 0.9
                            + glow(-0.12, -0.4, 1550.) * 0.8;
                        for z in 0..3 {
                            c[z] += p * [197., 255., 235.][z]
                                + glow(0.32, 0.39, 20.) * [14., 43., 50.][z];
                        }
                    }
                    for z in 0..3 {
                        sum[z] += c[z];
                    }
                    sum[3] += 1.;
                }
            }
            for z in 0..3 {
                rgba.push((sum[z] / sum[3].max(1.)) as u8);
            }
            rgba.push((sum[3] * 255. / 9.) as u8);
        }
    }
    rgba
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let sizes = [16usize, 24, 32, 48, 64, 128, 256];
    let mut head = vec![0u8, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = vec![];
    for n in sizes {
        let pixels = lens(n);
        if n == 256 {
            fs::write(out.join("lens.rgba"), &pixels).unwrap();
        }
        let mask = n.div_ceil(32) * 4 * n;
        let offset = 6 + sizes.len() * 16 + data.len();
        head.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        head.extend(((40 + pixels.len() + mask) as u32).to_le_bytes());
        head.extend((offset as u32).to_le_bytes());
        for field in [40u32, n as u32, 2 * n as u32, 0x200001, 0, 0, 0, 0, 0, 0] {
            data.extend(field.to_le_bytes());
        }
        for row in pixels.chunks_exact(n * 4).rev() {
            for p in row.chunks_exact(4) {
                data.extend([p[2], p[1], p[0], p[3]]);
            }
        }
        data.resize(data.len() + mask, 0);
    }
    head.extend(data);
    fs::write(out.join("lens.ico"), head).unwrap();
    fs::write(out.join("lens.rc"), "1 ICON \"lens.ico\"\n").unwrap();
    let root =
        PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
    let rc = fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap();
    assert!(Command::new(rc)
        .current_dir(&out)
        .args(["/nologo", "lens.rc"])
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-arg={}", out.join("lens.res").display());
}
