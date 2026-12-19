# TT Radio, iPhone uygulaması

SwiftUI + AVPlayer ile yazılmış native iPhone uygulaması. Sunucuya ihtiyaç duymaz:
istasyonları doğrudan internetten çalar (Wi-Fi veya mobil veri).

- Ekran kilitliyken de çalmaya devam eder.
- Ses, iPhone'un o an bağlı olduğu cihaza gider: arabanın Bluetooth sistemi, kulaklık, AirPlay.
- Kilit ekranında ve arabanın ekranında istasyon adı ile şarkı görünür.
- Direksiyondaki ve kulaklıktaki ileri/geri tuşları istasyon değiştirir.
- Bağlantı koparsa (tünel, Wi-Fi'dan mobil veriye geçiş) kendi kendine yeniden bağlanır.
- Evde Wi-Fi'dayken üstteki menüden VSX-824'ü (ya da Sonos'u) seçip amfide çalabilirsiniz.

## Kendi iPhone'unuza kurmak (ücretsiz)

1. App Store'dan Xcode'u, Homebrew ile XcodeGen'i kurun (`brew install xcodegen`).
2. Bu klasörde `xcodegen generate` çalıştırıp `Radio.xcodeproj` dosyasını açın.
3. Xcode > Settings > Accounts bölümünde Apple ID'nizi ekleyin.
4. Radio hedefinde Signing & Capabilities > Team kısmında kendi adınızı seçin.
5. iPhone'u kabloyla bağlayın, üstten seçin ve Çalıştır'a (▶) basın.
6. iPhone'da Ayarlar > Genel > VPN ve Cihaz Yönetimi'nden geliştiriciye güvenin.
   iPhone'da Geliştirici Modu'nu açmanız da istenebilir.

Ücretsiz Apple ID ile kurulan uygulama 7 günde bir yeniden kurulmalıdır.

## Arkadaşlara dağıtmak

- iPhone: Apple Developer Program (yılda 99 USD) gerekir. Sonra TestFlight ile
  bir bağlantı gönderirsiniz, arkadaşlarınız TestFlight uygulamasından kurar.
- Android: `downloads/TT-Radio-1.1.apk` dosyasını gönderin. Telefonda açıp
  "bilinmeyen kaynaklardan yüklemeye izin ver" demeleri yeterli. Ücretsiz.

