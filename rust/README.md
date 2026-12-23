# LastWave Rust Workspace

Zero-dependency, offline-safe Rust ports of LastWave's portable native audio,
USB audio, cryptographic vault, and `:core` logic. Existing C++, Kotlin,
Compose UI, Gradle, and CI files are untouched so current builds remain safe.

## Crates

- **`lastwave_audio`** (`rust/lastwave_audio/`):
  - `ring_buffer.rs` — port of `app/src/main/cpp/LockFreeRingBuffer.h`
  - `pcm.rs` — port of `app/src/main/cpp/PcmConverter.h`
  - `parametric_eq.rs` — port of `app/src/main/cpp/ParametricEq.{h,cpp}`
  - `dsd.rs` — port of `app/src/main/cpp/dsd/DsdDecimator.{h,cpp}`
  - `dsp.rs` — port of `app/src/main/cpp/DspProcessor.{h,cpp}` (uses `Weak<ControlState>` instead of raw pointers in the clarity broadcast registry)
  - `dsp_math.rs` — port of `playback/analysis/DspMath.kt`
  - `rate_path.rs` — port of `playback/analysis/RatePath.kt`
  - `secrets.rs` — pure-Rust SHA-256, HMAC-SHA256, constant-time compare, volatile zeroize, XOR fragment reconstruction, package allowlist, addon URL parser, and signer from `app/src/main/cpp/SecretsBridge.cpp`
  - `ffi.rs` — C ABI exports declared in `rust/include/lastwave_rust.h`
- **`decent_usb_audio`** (`rust/decent_usb_audio/`):
  - `pcm_pad.rs` — float/integer PCM conversions, bit-depth padding/packing, USB ISO timing, async feedback Q10.14/Q16.16 clock calibration, and 8-packet URB accumulator planner
  - `usbdevfs.rs` — Linux/Android `usbdevfs` isochronous URB ring driver (`submit`, `reap`, `pump`, `drain`, `set_alt_setting`, `attach_kernel_driver`, `reset`, `speed`)
- **`lastwave_automix`** (`rust/lastwave_automix/`):
  - `camelot.rs` — port of `AutoMixUnits.kt` (`CamelotKey`) and `AutoMixCamelotClassifier.kt`
  - `mix_curve.rs` — port of `MixCurve.kt`
  - `deck_eq.rs` — port of `DeckEqStage.kt` (sweeping Butterworth bass HPF / treble LPF)
  - `kick_tap.rs` — port of `KickTap.kt` (live kick onset detector + `kick_timing_offset_ms`)
  - `track_analyzer.rs` — port of `TrackAnalyzer.kt` (FFT, spectral flux, autocorrelation BPM + parabolic lag fit, Krumhansl-Kessler key estimation, level contour, phrase marks, 3-band waveform)
  - `transition_planner.rs` — port of `VocalCheck.kt` and `TransitionPlanner.kt`
- **`lastwave_media`** (`rust/lastwave_media/`):
  - `mp4_crypto.rs` — port of `Mp4EncryptionScanner.kt`
  - `mp4_flac.rs` — port of `Mp4FlacRemuxer.kt`
  - `ogg_opus.rs` — pure Ogg CRC-32, framing, lacing, and Opus packet duration parser from `WebmOpusRemuxer.kt`
  - `dsd_id3.rs` — port of `DsdMetadataReader.kt`
  - `lrc.rs` — port of `LyricsLrc.kt`
  - `tombstone.rs` — port of `TombstoneSummary.kt`
- **`lastwave_core`** (`rust/lastwave_core/`):
  - `release_checks.rs` — port of `core/.../update/ReleaseChecks.kt` (reuses `lastwave_audio::secrets::Sha256`)
  - `sentry_privacy.rs` — zero-regex port of `core/.../diagnostics/SentryPrivacy.kt`
  - `artist_helper.rs` — port of `util/ArtistHelper.kt`
  - `scrobble_meta.rs` — port of `util/ScrobbleMetadata.kt`
  - `playlist_namer.rs` — port of `data/naming/PlaylistNamer.kt`

## Intentionally kept in Kotlin / C++

- **UI & Android framework** (`ui/`, `widget/`, `tv/`, `wear/`, Hilt, Room, DataStore, Navigation Compose, Media3 ExoPlayer, InnerTubeX, Cast, Android Auto) — must remain Kotlin/Java to preserve the UI and Android integrations.
- **Google Oboe** (`AudioEngine.cpp`, `DirectOutputStream.cpp`) — C++ class API; keep a thin C++ Oboe shim that calls `lw_ring_*`, `lw_pcm_*`, `lw_dsp_*`, and `lw_peq_*`.
- **LGPL `libsoxr`** — remains a separate shared library per `app/src/main/cpp/CMakeLists.txt`.
- **`QualcommDirectBridge.cpp`** — calls private `aarch64` C++ ABI symbols in Android's `libaudioclient.so`; left in C++ until it can be tested on device.
- **JNI shims** — keep the `<jni.h>` wrappers in C++ forwarding into `rust/include/lastwave_rust.h` so JNI vtable offsets always come from the active NDK's `<jni.h>`.

## Verification & opt-in build

Host unit tests and Android target checks run without NDK:

```powershell
cargo test --manifest-path rust/Cargo.toml
cargo check --manifest-path rust/Cargo.toml --target aarch64-linux-android
cargo check --manifest-path rust/Cargo.toml --target armv7-linux-androideabi
cargo check --manifest-path rust/Cargo.toml --target x86_64-linux-android
```

To wire into Android builds once NDK/JDK are available, include
`rust/lastwave_rust.cmake`, call `lastwave_add_rust_staticlib(...)`, link the
generated `.a` archives, and update the C++ `<jni.h>` shims to forward into
`rust/include/lastwave_rust.h`.
