# Radyo Kumandası (DLNA Radio Remote)

> **Yeni: [TT Radio](tt-radio/)**. Telefonda, arabada ve evdeki alıcıda internet radyosu: native iPhone ve Android uygulamaları, arka planda çalma, arabanın Bluetooth sistemi ve direksiyon tuşları, evde alıcıya gönderme. Android sürümünü [buradan indirin](tt-radio/downloads/TT-Radio-1.1.apk).
>
> **New: [TT Radio](tt-radio/)**, internet radio on the phone, in the car and on the home receiver, with native iPhone and Android apps. [Download the Android app](tt-radio/downloads/TT-Radio-1.1.apk).

Eski ağ alıcılarında (örneğin Pioneer VSX serisi) dahili internet radyosu artık çalışmıyor: vTuner hizmeti kapandı ve birçok istasyon bu cihazların çözemediği HTTPS, AAC+ veya HLS formatlarına geçti.

**Radyo Kumandası** evdeki her zaman açık bir Linux bilgisayarda çalışan küçük bir Rust uygulamasıdır. Seçtiğiniz yayını ffmpeg ile çözer ve alıcıya DLNA/UPnP üzerinden kayıpsız FLAC olarak gönderir. Telefonunuzdan açtığınız bir sayfada istasyon seçer, arar, ekler ve silersiniz.

*English summary below.*

## Özellikler

- Telefona uygun, İngilizce web arayüzü; ana ekrana uygulama gibi eklenebilir
- İstasyonlar logolarıyla gösterilir. Logolar eklenirken otomatik bulunur (radio-browser.info), bilgisayarda saklanır ve Düzenle > Logo ile değiştirilebilir
- Tek dokunuşla istasyon çalma, durdurma, ses açma ve kısma
- İstasyon arama ([radio-browser.info](https://www.radio-browser.info)), "Sadece Türkiye" filtresiyle
- Yayın adresiyle elle ekleme; eklemeden önce yayın ffprobe ile test edilir
- HTTPS, AAC/AAC+, HLS (m3u8) ve MP3 yayınların hepsi çalar
- Kayıpsız ses: yayın alıcıya FLAC olarak gönderilir, ikinci kez sıkıştırılmaz (istenirse WAV ya da MP3 320)
- 3 bantlı ekolayzer (bas, orta, tiz) ve hazır ayarlar (Bas+, Vokal, Pop, Jazz, Rock, Gece)
- Varsayılan istasyonlar için bulunabilen en yüksek kaliteli yayınlar; aramada sonuçlar kaliteye göre sıralanır
- Yayın koparsa ya da takılırsa aynı istasyon kendiliğinden yeniden başlatılır (artan bekleme süreleriyle)
- Bilgisayar ya da servis yeniden başlarsa, alıcı hâlâ açıksa çalan istasyon kaldığı yerden devam eder
- İstasyon listesi bir JSON dosyasında saklanır
- Pioneer alıcılarda (IP kontrol portu 8102) istasyon seçilince alıcı kendiliğinden açılır ve ses tuşları alıcının sesini ayarlar. Diğer markalarda bu kısım sessizce atlanır.

Pioneer VSX-824 ile test edildi. DLNA MediaRenderer (AVTransport) destekleyen başka alıcılarla da çalışması beklenir.

## Gereksinimler

- Linux (ya da macOS) bilgisayar, alıcıyla aynı ağda
- `ffmpeg`, `ffprobe`, `curl`
- Derlemek için Rust: https://rustup.rs

## Kurulum

```sh
git clone https://github.com/tamertatlici/dlna-radio-remote
cd dlna-radio-remote
cargo build --release
AMP_HOST=192.168.1.50 ./target/release/radyo
```

Sonra telefonda `http://<bilgisayarın-ip-adresi>:8090` adresini açın. iPhone'da Paylaş > Ana Ekrana Ekle ile uygulama gibi kullanabilirsiniz.

Sürekli çalışması için örnek systemd servis dosyası: [`radyo-kumandasi.service`](radyo-kumandasi.service). İçindeki adımları izleyin.

## Ayarlar (ortam değişkenleri)

| Değişken | Varsayılan | Açıklama |
|---|---|---|
| `AMP_HOST` | (zorunlu) | Alıcının IP adresi |
| `AMP_UPNP_PORT` | `8080` | Alıcının DLNA kontrol portu |
| `RADYO_PORT` | `8090` | Web arayüzünün portu |
| `RADYO_DATA` | `~/.config/radyo-kumandasi/stations.json` | İstasyon listesinin dosyası |
| `RADYO_FORMAT` | `flac` | Alıcıya gönderilen format: `flac`, `wav` ya da `mp3` (320 kbps) |

## Güvenlik

Uygulamada şifre yoktur. Yalnızca ev ağınızda kullanın, internete açmayın.

---

## English

Old network receivers (e.g. Pioneer VSX) lost their built-in internet radio when vTuner shut down, and many stations now stream in formats these devices cannot decode (HTTPS, AAC+, HLS). This small Rust server runs on an always-on Linux box, decodes any stream with ffmpeg and hands it to the receiver over DLNA/UPnP as lossless FLAC (WAV or MP3 320 optional), with a 3-band equalizer. Dropped or frozen streams restart on their own, and playback resumes after a restart. A phone-friendly web page lets you play, stop, change volume, search stations (radio-browser.info) and add or remove them.

```sh
cargo build --release
AMP_HOST=<receiver-ip> ./target/release/radyo   # then open http://<this-machine>:8090
```

Requires `ffmpeg`, `ffprobe` and `curl`. Pioneer receivers also get auto power-on and volume control through their IP control port (8102). The UI is in English and shows each station by its logo (found automatically on radio-browser.info, cached locally, changeable under Edit > Logo). There is no authentication, so keep it on your home network.

## Lisans / License

MIT
