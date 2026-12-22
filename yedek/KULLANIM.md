# Kadraj • Tapo C211

Windows x64 için yerel RTSP görüntüleyici ve sanal kamera. Kadraj.exe’yi klasöründeki DLL ve iki ONNX modeliyle birlikte tut. Bu bilgisayarda FFmpeg ve OBS Studio 33.0.3 ile denendi. Başka bilgisayarda FFmpeg'i PATH'e ekle veya ffmpeg.exe dosyasını Kadraj.exe yanına koy. OBS Studio'yu Windows yükleyicisiyle kur.

## Önce kamerasız dene

1. OBS kapalıyken **Kamerasız dene** seçeneğine bas. Renkli hareketli deseni görmelisin.
2. **Sanal kamerayı başlat** düğmesine bas. Discord’da Kullanıcı Ayarları > Ses ve Görüntü > Kamera bölümünde **OBS Virtual Camera** seç. Escom’da kamera seçicisini kullan. Tarayıcı kamera izni isteyebilir. Bazı hizmetler sanal kamera kullanımını kısıtlayabilir.
3. Önizleme ve çıkış aynı kadrajı gösterir. Mikrofonu görüşme uygulamasından ayrıca seç. **Bağlantıyı kes** test görüntüsünü ve sanal çıkışı durdurur.

## Kamera gelince

1. Telefonundaki Tapo uygulamasında C211’i 2,4 GHz Wi-Fi ağına ekle. İlk kurulum için internet gerekebilir. PC aynı yerel ağda olmalı. Mümkünse PC'yi modeme Ethernet ile bağla.
2. Kamera ayarları > Gelişmiş ayarlar > Kamera hesabı bölümünde ayrı bir yerel hesap oluştur. Bu alana TP-Link bulut hesabının parolasını yazma. Cihaz bilgilerinden kameranın IPv4 adresini bul.
3. Kadraj’a yalnızca IP, yerel kullanıcı adı ve parolayı gir. **Ana akış** /stream1, **Düşük bant** /stream2 kullanır. RTSP adresi örneği `rtsp://192.168.1.120:554/stream1`. Kimlik bilgilerini adrese ekleme.
4. **Kameraya bağlan** düğmesine bas. Görüntü geldikten sonra yön düğmelerini birer kez dene. Cihaz yazılımına göre ONVIF hareket desteği değişebilir. Motor tepki vermiyorsa TCP 2020 erişimini, kamera hesabını ve cihaz saatini kontrol et. Video için TCP 554 gerekir. Modemde port yönlendirmesi açma.
5. **Kişi** veya **Yüz** seç. Birden çok hedef varsa önce merkeze ve güven puanına, sonra bir önceki konuma öncelik verilir. Kimlik tanıma yapılmaz. Kamera kendi kendine de takip ediyorsa Tapo'daki takibi kapat. Motorla takibi kapattığında dijital takip için 1× üzerinde yakınlaştır. Yön tuşu otomatik takibi kapatır. Dur, sonraki adımları iptal eder. Başlamış hareket kısa adım sonunda durur.
6. Sanal çıkışı başlat ve görüşme uygulamasından seç. OBS’de aynı anda sanal kamera yayını başlatma. Kadraj açık kalmalı.

## Kısayollar

Kısayollar ekranında bir eylemin yanındaki kutuya tıkla ve istediğin tuşa ya da tuş birleşimine bas. Örneğin 2× için Shift + F7, 5× için F8 seçebilirsin. × atamayı siler, Esc iptal eder. Ayarlar otomatik kaydedilir. Windows’un ayırdığı kombinasyonlar çalışmayabilir.

Bağlantı sırasında kısayollar diğer uygulamalarda da çalışır. Yazarken yanlışlıkla kamerayı oynatmamak için tek harf yerine işlev tuşlarını tercih edebilirsin. Kurulum ve kısayol pencereleri açıkken atamalar duraklatılır.

| İşlem | Varsayılan |
|---|---|
| Yön | Ctrl + Alt + ok tuşları |
| Yakınlaştır / uzaklaştır | Ctrl + Alt + Page Up / Page Down |
| 1× görünüm | Ctrl + Alt + Home |
| 2×, 5× ve 10× | İlk açılışta boş |

## Yumuşak zoom

Önizlemenin altından 1×, 2×, 5× veya 10× seç. Kaydırıcı ara değerleri, + ve − düğmeleri 0,25× adımları ayarlar. Yeşil sayı geçiş sırasında gerçek büyütmeyi gösterir. Aynı geçiş sanal kameraya da uygulanır. Dijital büyütmede özellikle 10× seviyesinde görüntü ayrıntısı azalır.

Sağdaki **Zoom hızı** kaydırıcısıyla geçişleri 0,25× ile 3× arasında ayarla. 1× düğmesi standart hıza döner. Hız tercihi kaydedilir.

Yakınlaştırdıktan sonra önizlemeyi sol fare tuşuyla sürükle. Bu hareket otomatik takibi kapatır ve yalnızca dijital kadrajı değiştirir. Önizlemeye çift tıklamak aynı büyütmede kadrajı ortalar. 1× büyütmeye döndüğünde tüm görüntü görünür.

## CPU ölçümü

Bu bilgisayarda 16 mantıksal işlemci üzerinden her koşul için 15 saniyelik birer ölçüm alındı. Kadraj ve ona bağlı FFmpeg'in işlemci süreleri toplam kapasiteye oranlandı. Hareketli test deseni 1280 × 720, 20 fps, sabit 5× zoom ve takip kapalıyken kullanıldı. OBS satırında sanal çıkış açık, görüşme uygulaması bağlı değildi.

| Durum | Önce | Sonra |
|---|---:|---:|
| Önizleme | %2,58 | %1,33 |
| Önizleme ve OBS | %3,17 | %1,27 |

Kısa ölçümlerde zamanlama farkları olabilir. Bunlar gerçek RTSP akışı, görüşme veya yapay zekâ takibi için bir üst sınır değildir. Yeni sürüm desteklenen sistemlerde önizlemeyi GPU ile çizer. Sanal kameraya NV12 görüntü verir.

## Yerel ağ ve gecikme

Kadraj yalnızca özel IPv4 adreslerini kabul eder. Video TCP üzerinden H.264 olarak gelir. Görüntü 1280 × 720’ye ölçeklenir. Sanal sürücü 30 fps bildirir, benzersiz kare sayısı kameraya bağlıdır. Önizlemedeki fps değeri alınan kareleri sayar. RTSP, Wi-Fi ve kod çözme gecikme ekler. Takılma varsa düşük bant seçeneğini dene.

Parola diske veya FFmpeg komut satırına yazılmaz. IP, akış seçimi ve kısayollar ayarlar.json içinde tutulur. Görüntü kaydedilmez. RTSP şifreli değildir, güvenilir ağ kullan. Kameranın kendi internet bağlantısını engellemek için kurulumdan sonra yönlendiricide kameraya sabit DHCP adresi ayır ve yalnızca kameranın WAN erişimini engelle. LAN erişimini koru. Bulut özellikleri ve saat eşitleme etkilenebilir. Kadraj yönlendiricini değiştirmez. Discord veya Escom aramada görüntüyü karşı tarafa iletir.

## Kaynak ve doğrulama

Rust MSVC x64 ile proje klasöründe `cargo build --release --locked` ve `cargo test --release --locked` çalıştırılabilir. Derlediğin exe'yi modeller ve onnxruntime.dll ile aynı klasöre koy. Testler için FFmpeg, boş bir yerel TCP 2020 portu ve kapalı sanal kamera gerekir.

13 test geçmiştir. Yerel RTSP test sunucusu, örnek ONVIF yanıtları ve OBS Virtual Camera üzerinden FFmpeg ile görüntü alımı doğrulandı. Model testleri boş kare üzerinde çıkarımı doğrular. Gerçek C211, gerçek hedefte takip doğruluğu, Discord ve Escom görüşmeleri henüz denenmedi.

- [TP-Link RTSP ve ONVIF rehberi](https://www.tp-link.com/us/support/faq/2680/)
- [OBS Studio](https://obsproject.com/) ve [FFmpeg](https://ffmpeg.org/)
- [UltraFace RFB 320](https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB) ve [OpenCV Zoo YOLOX](https://github.com/opencv/opencv_zoo/tree/main/models/object_detection_yolox)
- [ONNX Runtime](https://github.com/microsoft/onnxruntime) 1.28.0. Lisans dosyaları bu klasördedir.
