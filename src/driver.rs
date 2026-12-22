use std::{
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::System::Registry::*;
/// Reads the default text value of a key from the registry.
fn registry(root: HKEY, path: &str) -> Option<String> {
    let path: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 2048];
    let mut bytes = 4096u32;
    let status = unsafe {
        RegGetValueW(
            root,
            path.as_ptr(),
            ptr::null(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let text = String::from_utf16_lossy(&buf);
    let text = text.split('\0').next()?.trim_matches('"');
    (status == 0 && !text.is_empty()).then(|| text.to_owned())
}
/// The library folders in Steam's libraryfolders.vdf. Games can be on any drive.
fn libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| l.trim().strip_prefix("\"path\""))
        .map(|v| PathBuf::from(v.trim().trim_matches('"').replace(r"\\", r"\")))
        .collect()
}
/// The script that registers the virtual camera, from the OBS or the Steam installation.
fn installer() -> Option<PathBuf> {
    const STEAM: &str = r"C:\Program Files (x86)\Steam";
    let vdf = Path::new(STEAM).join(r"steamapps\libraryfolders.vdf");
    let mut steam = libraries(&std::fs::read_to_string(vdf).unwrap_or_default());
    steam.push(STEAM.into());
    let own = registry(HKEY_LOCAL_MACHINE, r"SOFTWARE\OBS Studio").map(PathBuf::from);
    own.into_iter()
        .chain([r"C:\Program Files\obs-studio".into()])
        .chain(steam.iter().map(|p| p.join(r"steamapps\common\OBS Studio")))
        .flat_map(|p| [r"core\win-dshow\data", r"data\obs-plugins\win-dshow"].map(|d| p.join(d)))
        .map(|p| p.join("virtualcam-install.bat"))
        .find(|p| p.is_file())
}
pub fn installed() -> bool {
    registry(
        HKEY_CLASSES_ROOT,
        r"CLSID\{A3FCE0F5-3493-419F-958A-ABA1250EC20B}\InprocServer32",
    )
    .is_some_and(|p| Path::new(&p).is_file())
}
pub fn guide(ui: &mut eframe::egui::Ui) {
    if !installed() {
        ui.colored_label(
            eframe::egui::Color32::LIGHT_RED,
            "OBS Virtual Camera sürücüsü bulunamadı.",
        );
        if let Some(script) = installer() {
            ui.small("Bu düğme OBS’nin sanal kamera kurulum aracını yönetici izniyle açar. Sonra görüşme uygulamanı yeniden başlat.");
            if ui.button("OBS sanal kamerayı onar").clicked() {
                use windows_sys::Win32::UI::Shell::ShellExecuteW;
                let path: Vec<_> = script.to_string_lossy().encode_utf16().chain([0]).collect();
                let verb: Vec<_> = "runas\0".encode_utf16().collect();
                unsafe {
                    ShellExecuteW(
                        ptr::null_mut(),
                        verb.as_ptr(),
                        path.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        1,
                    );
                }
            }
        } else {
            ui.label("OBS Studio’yu obsproject.com adresinden kur, sonra bu pencereyi yeniden aç.");
        }
    } else {
        ui.label("OBS sürücüsü bulundu.");
    }
    ui.label("OBS kapalıyken Kadraj’da sanal kamerayı başlat. Discord veya Escom’da OBS Virtual Camera seç.");
    ui.small("Görüşme uygulamaları görüntüyü internet üzerinden paylaşabilir.");
}
#[test]
fn steam_libraries() {
    let v = libraries("\"0\"\n{\n\t\"path\"\t\t\"C:\\\\Steam\"\n\t\"label\"\t\"\"\n\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n}");
    assert_eq!(v, [Path::new(r"C:\Steam"), Path::new(r"D:\SteamLibrary")]);
    eprintln!("OBS: kayitli {} kurulum araci {:?}", installed(), installer());
}
