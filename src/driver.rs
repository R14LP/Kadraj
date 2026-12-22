use std::ptr;
const INSTALLER: &str = r"C:\Program Files (x86)\Steam\steamapps\common\OBS Studio\core\win-dshow\data\virtualcam-install.bat";
pub fn installed() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let path: Vec<_> = "CLSID\\{A3FCE0F5-3493-419F-958A-ABA1250EC20B}\\InprocServer32\0"
        .encode_utf16()
        .collect();
    let mut buf = [0u16; 2048];
    let mut bytes = 4096u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            path.as_ptr(),
            ptr::null(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    status == 0
        && std::path::Path::new(
            String::from_utf16_lossy(&buf)
                .trim_end_matches('\0')
                .trim_matches('"'),
        )
        .is_file()
}
pub fn guide(ui: &mut eframe::egui::Ui) {
    if !installed() {
        ui.colored_label(
            eframe::egui::Color32::LIGHT_RED,
            "OBS Virtual Camera sürücüsü bulunamadı.",
        );
        if std::path::Path::new(INSTALLER).is_file() {
            ui.small("Bu düğme Steam’deki OBS kurulum aracını yönetici izniyle açar. Sonra görüşme uygulamanı yeniden başlat.");
            if ui.button("OBS sanal kamerayı onar").clicked() {
                use windows_sys::Win32::UI::Shell::ShellExecuteW;
                let path: Vec<_> = INSTALLER.encode_utf16().chain([0]).collect();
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
            ui.label("OBS Studio’yu sanal kamera sürücüsüyle kur.");
        }
    } else {
        ui.label("OBS sürücüsü bulundu.");
    }
    ui.label("OBS kapalıyken Kadraj’da sanal kamerayı başlat. Discord veya Escom’da OBS Virtual Camera seç.");
    ui.small("Görüşme uygulamaları görüntüyü internet üzerinden paylaşabilir.");
}
