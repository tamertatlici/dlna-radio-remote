# TT Radio

Internet radio from around the world, on your phone, in the car and on the network receiver in your living room.

The phone apps play stations straight from the internet over Wi-Fi or mobile data, keep playing with the screen locked, and send the sound wherever the phone is connected: the speaker, headphones, a car's Bluetooth system or AirPlay. The station and song show on the lock screen and the car display, and headset and steering wheel buttons step through stations. At home, the apps can also hand a station to a network AV receiver or speaker through a small server on an always-on computer.

## Download

- **Android:** [`downloads/TT-Radio-1.1.apk`](downloads/TT-Radio-1.1.apk). Open it on the phone and allow installing from this source. Android 8 or later.
- **iPhone:** build it yourself with Xcode from [`ios/`](ios/) (see [`ios/KURULUM.md`](ios/KURULUM.md)). A free Apple ID installs it on your own iPhone for 7 days at a time.

## What it does

- Plays HLS (`.m3u8`), Icecast and Shoutcast streams in AAC, HE-AAC and MP3, and shows the song title when the station sends one.
- Rides out weak connections: after the sound runs dry it refills a cushion (4 seconds on Wi-Fi, 10 on mobile data) before playing on, a stall that lasts too long reconnects with growing pauses, and a station that keeps failing moves on to its backup links. Most built-in stations carry backup links, and more are looked up in the Radio Browser directory. With no connection at all it waits and plays on when the connection is back.
- Volume, mute and a three-band equalizer (bass, mid, treble) with presets. On iPhone the equalizer plays MP3 and AAC streams through an audio engine (AVPlayer cannot shape live streams) and switches HLS stations to their MP3/AAC link when they have one. On Android it works on every stream. On the home receiver, mute goes to the receiver and the equalizer to the home server.
- Built-in stations from Türkiye, Canada, the UK, Germany and France, plus search across the free [Radio Browser](https://www.radio-browser.info) directory.
- Favorites, adding a station by its stream link, a sleep timer, English and Turkish.
- On the home Wi-Fi, plays on a network receiver or speaker through `radio-server`, with volume and power for receivers that allow remote control:
  - Pioneer receivers with the older IP control protocol (port 8102 or 23), such as the VSX-824.
  - Onkyo, Integra and newer Pioneer receivers (eISCP, port 60128).
  - Denon and Marantz receivers (telnet control, port 23).
  - Yamaha MusicCast devices.
  - Any DLNA/UPnP media renderer, such as Sonos, for playback without power and input control.

  So far this is tested on a Pioneer VSX-824. The other brands follow their published control protocols and still need testing on real devices.

## Project layout

| Folder | What it is |
| --- | --- |
| `ios/` | Native iPhone app: SwiftUI and AVPlayer, background audio, Bluetooth and AirPlay output, lock screen and remote controls. |
| `android/` | Native Android app: Kotlin, Jetpack Compose and Media3 (ExoPlayer with a media session service). |
| `core/` | `radio-core`, the Rust library: discovery (SSDP, eISCP broadcast, subnet scan), receiver control, DLNA/UPnP playback and a relay that turns any stream into one a receiver can play, with an optional 3-band equalizer through ffmpeg. Also builds `radioctl` and `radio-server`. |
| `ui/` | The web interface: plain HTML, CSS and JavaScript, no build step. `radio-server` serves it. |
| `src-tauri/` | An earlier Tauri 2 Android app that wraps the web interface. |

## Building

**iPhone** (macOS with Xcode and [XcodeGen](https://github.com/yonaskolb/XcodeGen)):

```sh
cd ios && xcodegen generate && open Radio.xcodeproj
```

Pick your team under Signing & Capabilities and run it on a connected iPhone. `iphoneye-kur.sh` does the same from the command line once your Apple ID is added in Xcode.

**Android** (JDK 17 and the Android SDK):

```sh
cd android && ./gradlew assembleRelease
```

**Home server** (Linux or macOS with Rust and ffmpeg, on the same network as the receiver):

```sh
cd core && cargo build --release
./target/release/radio-server ../ui 8091     # then open http://<this-computer>:8091
```

The phone apps look for the home server at `http://10.0.0.53:8091`. Change `HomeReceiver` in the iOS and Android sources if yours runs at another address.

### `radioctl`

```sh
radioctl discover            # receivers and speakers on the network
radioctl status 10.0.0.190   # power, input, volume (read only)
radioctl sinks 10.0.0.190    # audio formats the renderer accepts
radioctl play 10.0.0.190 <stream-url> "Station name" --yes
radioctl stop 10.0.0.190 --yes
```

## Notes

- The apps allow plain `http://` stations because receivers and many stations only speak `http://`.
- `radio-server` has no password. Keep it on your home network.
- TT Radio does not collect any data. Searches go straight from the device to Radio Browser.
