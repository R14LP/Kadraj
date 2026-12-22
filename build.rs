use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
const SIZES: [usize; 7] = [16, 24, 32, 48, 64, 128, 256];
// logo.rgba holds the logo at every size in SIZES, one after another, as plain RGBA.
fn lens(n: usize) -> Vec<u8> {
    let all = fs::read("logo.rgba").unwrap();
    let bytes = |n: &usize| n * n * 4;
    assert_eq!(all.len(), SIZES.iter().map(bytes).sum::<usize>());
    let start: usize = SIZES.iter().take_while(|&&s| s != n).map(bytes).sum();
    all[start..start + bytes(&n)].to_vec()
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=logo.rgba");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut head = vec![0u8, 0, 1, 0, SIZES.len() as u8, 0];
    let mut data = vec![];
    for n in SIZES {
        let pixels = lens(n);
        if n == 256 {
            fs::write(out.join("lens.rgba"), &pixels).unwrap();
        }
        let mask = n.div_ceil(32) * 4 * n;
        let offset = 6 + SIZES.len() * 16 + data.len();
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
    match resource(&out) {
        Some(object) => println!("cargo:rustc-link-arg={}", object.display()),
        // The app works without it. Only the icon of the exe file is missing then.
        None => println!("cargo:warning=windres veya rc.exe bulunamadı, exe simgesiz derlendi"),
    }
}
/// Compiles the icon with the tool that fits the linker: windres for GNU, rc.exe for MSVC.
fn resource(out: &Path) -> Option<PathBuf> {
    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|v| v == "gnu");
    let (tool, args, object) = if gnu {
        let args = ["-O", "coff", "lens.rc", "lens.o"];
        (PathBuf::from("windres"), args.to_vec(), "lens.o")
    } else {
        let kits = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?);
        let rc = fs::read_dir(kits.join("Windows Kits/10/bin"))
            .ok()?
            .flatten()
            .map(|e| e.path().join("x64/rc.exe"))
            .filter(|p| p.is_file())
            .max()?;
        (rc, vec!["/nologo", "lens.rc"], "lens.res")
    };
    let done = Command::new(tool).current_dir(out).args(args).status();
    done.is_ok_and(|s| s.success()).then(|| out.join(object))
}
