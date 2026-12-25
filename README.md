<div align="center">

<img src="src/assets/vesper-logo.png" width="96" alt="Vesper Logo" />

# Vesper

**Bit-Perfect Local Audiophile Music Player for Windows**

[![Release](https://img.shields.io/github/v/release/huynguyen020705/vesper?style=flat-square&color=818CF8)](https://github.com/huynguyen020705/vesper/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0A0B0D?style=flat-square&logo=windows&logoColor=F3F4F6)](#download--installation)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-WASAPI%20%C2%B7%20ASIO%20%C2%B7%20DSD-34D399?style=flat-square&logo=rust&logoColor=white)](#audio-pipeline-architecture)
[![React](https://img.shields.io/badge/React-19-60A5FA?style=flat-square&logo=react&logoColor=white)](#tech-stack)
[![License](https://img.shields.io/badge/license-MIT-8A8F98?style=flat-square)](LICENSE)

[Download](#download--installation) · [What's New](#whats-new-in-v049) · [Features](#key-features) · [Architecture](#audio-pipeline-architecture) · [Shortcuts](#keyboard-shortcuts) · [Build from Source](#building-from-source)

</div>

---

## Overview

**Vesper** is a 100% local, minimalist audiophile music player for Windows designed around two non-negotiable goals: **reference-grade audio fidelity** and a **distraction-free listening experience**.

Unlike Electron or browser-based players that route audio through Web Audio API or HTML5 `<audio>`, **100% of Vesper's decoding, resampling, convolution, DSP, spectral analysis, and hardware output runs natively in Rust**. Vesper stays **offline by default**—no streaming services, no UPnP/DLNA, no telemetry—with only two strictly opt-in user-triggered actions: saving a local `.lrc` sidecar from LRCLIB and checking GitHub Releases for updates.

---

## What's New in v0.4.9

Close-to-Tray & **Windows 11 Taskbar Dynamic Island** mini-player release:

- **Close-to-Tray & Island Policies:** Configurable close button (`X`) behavior (`When Playing` / `Always Hide to Tray` / `Exit Vesper`) and Island visibility (`When Minimized to Tray` / `Always Visible` / `Off`), clean Tray / single-instance restore, and `tauri-plugin-window-state` denylist for `"taskbar-island"`.
- **TranslucentTB-Safe Win32 Overlay (`src-tauri/src/platform/taskbar_island.rs`):** Dedicated transparent Tauri overlay window (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) positioned over `Shell_TrayWnd` (no `SetParent`) across 100%/125%/150% DPI, horizontal drag-and-drop with persisted `offsetXPx` + **Reset Position**, and an idle-sleeping `vesper-island-watcher` keeping `HWND_TOPMOST` above the Taskbar while auto-hiding during Fullscreen or auto-hidden Taskbar states.
- **Compact Pill & Hover Expand Dynamic Island (`TaskbarIslandView.tsx`):** 38px compact pill (cover art + Bit-Perfect/Enhanced dot, Synced Lyrics with auto-fallback to Track Info + marquee, 10-bar Mini FFT, `Prev/Play-Pause/Next`, and 2px bottom progress bar) expanding upward to a bottom-anchored 116px deck (seekbar, quality badge, Lyrics/Track toggle, Shuffle/Auto-DJ cycle, Settings & Restore buttons) plus native Win32 right-click menu.
- **Per-Window FFT Fan-Out & Settings Integration:** Splits FFT subscriptions per window label so `main` unsubscribes immediately when hidden to Tray; adds the **Tray & Island** tab in `AudioOutputDrawer` and quick actions in the Command Palette (`Ctrl+K`).

---

## Previous Releases

### Earlier in v0.4.8

100% local, offline-first **Auto-DJ** release:

- **Local Auto-DJ Engine (`src-tauri/src/library/auto_dj.rs`):** Curates an endless listening queue strictly on local SQLite metadata using a lightweight `SplitMix64` PRNG — zero network calls and zero extra Cargo dependencies.
- **Sources, Modes & Album Unit:** Choose from `All Library`, `Favorites`, `Smart Playlist`, `Playlist`, or `Folder` plus quick `Hi-Res` / `DSD` / `DR ≥ 10` filters; select `Balanced`, `Prefer Favorites`, `Rediscover`, `Recently Added`, or `High Dynamic Range`; queue individual tracks or complete albums in `(disc_number, track_number)` order.
- **4-Tier Anti-Repeat & Local Similarity:** Enforces `minArtistGap`, `minAlbumGap`, and `noRepeatTrackHours` with graceful relaxation on small pools, combined with genre Jaccard overlap, release era proximity, DR proximity, `artistBias`, and an optional **Same Sample Rate Family (`44.1k / 48k`)** toggle to minimize DAC relay switching in Exclusive / ASIO mode.
- **Manual Priority Queue & Shuffle Fix:** Tracks carry `User` vs `AutoDj` origin; *Play Next* inserts right after the current track, *Queue Last* stays strictly before upcoming `Auto-DJ` entries, history trims cleanly with `retainHistory`, and standard `Shuffle` now caches its next pick so `sync_gapless_preload()` stays deterministic.
- **New UI Controls & Shortcuts:** 3-state Shuffle button (**Off → Shuffle → Auto-DJ**, right-click for settings), split **Up Next / Auto-DJ** Queue view with `AUTO` badge, **Regenerate** button, and per-row remove, a dedicated **Auto-DJ** drawer tab, track context menu items (*Queue Last* / *Start Auto-DJ from this track*), Command Palette entries, and `Ctrl+B` quick toggle.
- **SMTC Sync & Authoritative Queue Events:** Centralizes queue advancement on `AppState` across `TrackFinished`, IPC, tray, and SMTC hardware media keys, keeping Windows media flyout metadata in sync and broadcasting `player://queue-updated`.

---

### Earlier in v0.4.7

Critical startup hotfix:

- **Fixed Startup Flash / Black Screen (`v0.4.6` Regression):** Moves `useLayoutEffect` above the `EmptyState` early return in `MainView.tsx` so React's Rules of Hooks are never violated when library hydration finishes.
- **Top-Level Error Boundary:** Wraps `<App />` in a styled React `ErrorBoundary` with a Reload button so any unexpected UI render exception surfaces cleanly instead of blanking the screen.

---

### Earlier in v0.4.6

Library browsing polish and smart album grouping:

- **Menu Persistence & Scroll Position Restoration:** Remembers the active sidebar menu and track sort across restarts, restores exact scroll offsets before paint (`useLayoutEffect`) when returning from Album, Artist, Folder, or Playlist detail views (zero React re-renders while scrolling), and supports `Esc` + Mouse Back button navigation.
- **Unified Split-Album Grouping:** Groups tracks sharing the same Unicode-normalized album title via Union-Find across featured/collaborating artist tokens (e.g., `Wren Evans` + `Wren Evans; itsnk`), shared content-hashed cover art, or dedicated album subfolders — merging split albums immediately on existing SQLite libraries without rescanning while keeping unrelated same-title albums and `Unknown Album` separate.

---

### Earlier in v0.4.5

Layout polish release:

- **Symmetric Floating Player Bar Margins:** Positions the floating `PlayerBar` wrapper across `left-[224px] right-0 px-4` (instead of `inset-x-0 pl-[224px] px-4`, where `px-4` overrode `pl-[224px]`), giving equal `16 px` left and right margins from the sidebar and window edge across all viewport widths.

---

### Earlier in v0.4.4

Visualizer stability fix for track switching and Now Playing transitions:

- **Fixed Real-Time FFT Spectrum Freeze:** Prevents a late `unsubscribe_fft` IPC call from wiping out a newer `subscribe_fft` channel when `PlayerBar` (`MiniSpectrumCanvas`) unmounts and `NowPlayingView` (`WideSpectrumCanvas`) mounts in the same render commit, using a monotonic generation-guarded `FftChannelSlot` in Rust and a 200 ms unsubscribe debounce in `fftHub.ts`.
- **Stale Buffer Drain & Smooth Idle Decay:** Drains buffered FFT ringbuf samples when playback stops/pauses and smoothly decays spectrum bars to idle if no fresh frame arrives within 450 ms (instead of freezing mid-air), while unifying DPR canvas transform scaling (`ctx.setTransform`).

---

### Earlier in v0.4.3

Critical updater hotfix and verified one-click installer updates:

- **Fixed Crash on Check Updates & Fetch `.lrc` (`0xc0000409`):** Explicitly configures `ureq 3.6` with `TlsProvider::NativeTls` + `RootCerts::PlatformVerifier` (Windows Schannel) instead of leaving `ureq`'s default `Rustls` provider active when only `native-tls` is compiled.
- **Off-UI-Thread Async Network Commands:** Moves `check_for_updates` and `fetch_and_save_lyrics` onto `tokio::task::spawn_blocking` so HTTPS requests never block the WebView2 UI thread.
- **One-Click SHA-256-Verified In-App Update:** When a newer release is found, clicking **Update Now** downloads the official `Vesper_*_x64-setup.exe` installer from GitHub Releases, verifies its SHA-256 hash against `SHA256SUMS.txt` (rejecting untrusted URLs, unsafe filenames, or mismatches), launches the installer, and cleanly exits Vesper to apply the upgrade.

---

### Earlier in v0.4.2

Precision DSP, ASIO hardening, modular engine architecture, offline fonts, and expanded verification:

- **24-bit Grade Polyphase Minimum-Phase Resampler & Exact FFT Flush:** Upgrades the minimum-phase interpolator to a Kaiser (`β = 13.5`) prototype with 128-branch 4-point Lagrange cubic interpolation achieving `≤ −131.8 dB` THD+N, `≤ −133.9 dB` stopband/image rejection, `±0.0008 dB` passband ripple, `0.000` pre-ringing, and `~15× realtime` throughput at `44.1 → 384 kHz` stereo. `LinearFftBackend` now compensates `output_delay()` and flushes to exact target frame length (`LenErr = 0`).
- **Hardened ASIO Output (`Beta`):** Adds `catch_unwind` FFI guards around all 4 `extern "C"` callbacks, fixes selector constants (`kAsioResyncRequest = 5`, `kAsioLatenciesChanged = 6`), tracks partial/full underruns + `underrun_frames` (also in WASAPI), synchronizes shutdown via `callback_in_flight` (200 ms timeout), enforces a single-stream guard, and adds a non-blocking STA message pump.
- **Honest SACD DST Handling:** Validates the uncompressed 1-byte DST header per ISO/IEC 14496-3 Subpart 10 and surfaces a dedicated `AudioError::UnsupportedDst` toast when encountering DST-compressed SACD discs.
- **Modular Audio Engine & Expanded Tests/CI:** Splits `audio/engine` into `mod.rs` / `orchestrator.rs` / `session.rs` with bounded backoff (`1 → 2 → 4 ms`), adds inline unit tests across DSP/CUE/M3U8, end-to-end 16/24-bit Bit-Perfect buffer verification (streaming & Memory Play), and release-mode resampler precision tests in GitHub Actions CI.
- **100% Offline Fonts & Tightened CSP:** Bundles variable `Inter` and `JetBrains Mono` `.woff2` (`vietnamese`, `latin-ext`, `latin`, ~207 KB) locally under `src/assets/fonts/`, removes Google Fonts origins from `index.html` and the CSP, and documents CSP rationale in [`docs/SECURITY_CSP.md`](docs/SECURITY_CSP.md).

---

### Earlier in v0.4.1

Hardening, DSP accuracy, security, and CI release:

- **Compact Memory Play (3×–6× less RAM):** Stores a single native compact buffer per track (`i16` for ≤16-bit PCM, `i32` for 24/32-bit PCM & DoP, `u8` for Native DSD) instead of dual `f64 + i32` arrays, converting to `f64` per chunk while preserving bit-exact bypass output.
- **True Polyphase Minimum-Phase Resampling:** Replaces the `rubato::Fft` + 65-tap post-filter chain with a real causal 256-branch polyphase minimum-phase FIR interpolator derived via real-cepstrum Hilbert reconstruction — genuinely eliminating pre-ringing while keeping throughput far above real-time at 384 kHz.
- **Hardened WASAPI Output:** Adds integer PCM (`16 / 24 / 32-bit`) shared-mode volume scaling and inspects raw Windows `HRESULT` codes directly for `AUDCLNT_E_DEVICE_INVALIDATED` and `AUDCLNT_E_DEVICE_IN_USE` retries.
- **Signal Path Transparency & Security:** Clarifies `DAC Hardware Vol` bit-exactness dependence, marks **ASIO Direct (Beta)**, documents uncompressed DSD limits for SACD `.iso` / WavPack DSD, narrows `assetProtocol.scope` to `["$APPCACHE/covers/**"]` with automatic cover caching, updates MSRV to **Rust 1.89+**, and adds **GitHub Actions CI**.

---

## Previous Major Release (v0.4.0 — Vesper Next)

**Vesper Next** brings three major milestones into a unified flagship release:

- **ASIO Output, Native DSD & 768 kHz:** Pure-Rust Windows COM `IASIO` bridge with Native DSD64–DSD512, vendor Control Panel launcher, and WASAPI Exclusive probing expanded to `705.6 / 768 kHz`.
- **Memory Play & Exclusive Volume Control:** Pre-decode full tracks into RAM (`512 MB / 1 GB / 2 GB` budget) with gapless preloading; choose `Fixed 0 dB`, `Hardware Endpoint (UAC2)`, or `64-bit Float Dithered Software Volume`.
- **Studio DSP & Local Formats:** 3-stage cascaded DSD-to-PCM decimator, PCM → DSD Sigma-Delta modulator (`DSD64/128/256`), Partitioned FFT Overlap-Save Convolution (`.wav` IR, mono/stereo/true-stereo), BS2B headphone crossfeed, Headroom & live Clip/Peak detector, **WavPack (`.wv` PCM & DSD)**, and **SACD ISO (`.iso`)**.
- **Audiophile Library Tools:** Background **EBU R128 / True Peak / Dynamic Range (`DR`)** scanner, built-in **Tag & Cover Art Editor**, **Multi-Version Album Grouping**, **Focus Filters & Smart Playlists**, **PDF Booklet** launcher, **`.m3u` / `.m3u8` Import & Export**, local **Play History & Listening Stats**, and manual **`.lrc` Saver**.
- **Windows Integration & Lyrics Polish:** **Windows SMTC** media controls, 12 File Associations + Single-Instance Open With + Drag-and-Drop, **luminous leading-edge word-sweep lyrics** (zero bleed onto upcoming words), and generation-guarded atomic progress reset on mid-track switching.

---

## Key Features

### Audio Engine & Local Format Support
- **100% Native Rust Decoding** via `symphonia 0.6` and `symphonia-opus`: **FLAC, WAV, ALAC, AIFF, MP3, OGG Vorbis, and Opus**.
- **WavPack (`.wv`)** support for PCM (`wavicle 0.2`) and **uncompressed WavPack 5 DSD (mode 0)** blocks.
- **SACD ISO (`.iso`)**: parses `SACDMTOC` directly into playable virtual tracks for **uncompressed DSD streams only** (`is_dst == false` or `DSTCoded == 0`). **DST-compressed SACD frames are not supported yet** and return `"DST-compressed SACD is not supported yet"`. Supports stereo and **ITU-R BS.775 5.0/5.1 → 2.0** downmix.
- **DSD Playback (`.dsf` / `.dff`)**: **ASIO Native DSD64–DSD512**, **DoP v1.1** (`0x05`/`0xFA` markers), and a **3-stage cascaded polyphase / half-band DSD-to-PCM decimator** with selectable low-pass cutoff (`24 / 30 / 50 kHz`), target PCM rate (`88.2 / 176.4 / 352.8 kHz`), and gain compensation (`+0 / +6 dB`).
- **Gapless Playback & CUE Sheets**: background pre-buffering for seamless transitions (zero-gap in-place decoder swap when formats match) plus automatic `.cue` sheet parsing into virtual tracks.

### Windows Audio Output & Hardware Engine
- **WASAPI Exclusive Mode (Event-Driven)** via `wasapi 0.28` with automatic sample-rate and bit-depth matching up to **`705.6 / 768 kHz`**.
- **ASIO Output Backend (Beta)** (pure-Rust x64 COM `IASIO` bridge on `windows 0.62`): enumerates installed drivers, launches the native ASIO Control Panel, supports `Int16/24/32/Float32/Float64` PCM up to `768 kHz` and **Native DSD64–DSD512** (`DSDInt8MSB1/LSB1/NER8`). *ASIO is currently in Beta — prefer **WASAPI Exclusive** unless verified with your DAC driver.*
- **Hot-Switch & Safe Fallback**: switch seamlessly between `WASAPI Exclusive`, `ASIO (Beta)`, and `WASAPI Shared`, with automatic fallback to Shared mode when needed and graceful **hot-unplug USB DAC recovery**.
- **Memory Play (RAM Preloading)**: decodes the active track (and gapless next track) into a single compact RAM buffer (`i16` / `i32` / `u8`) under a configurable budget (`512 MB / 1 GB / 2 GB`) to eliminate disk I/O jitter; falls back automatically to streaming for oversized files.
- **Exclusive / ASIO Volume Control**:
  - **Fixed 0 dB** (full bit-perfect output for external DAC/amp volume control)
  - **Hardware Endpoint Volume** (`IAudioEndpointVolume` / UAC2 — bit-exactness depends on your DAC's hardware volume circuit)
  - **64-bit Float Dithered Software Volume** (smooth de-zippered attenuation; Signal Path transparently switches from `Bit-Perfect` to `Enhanced (64-bit Volume)` below `0 dB`).
- **Zero-Allocation Real-Time Thread**: scheduled under Windows MMCSS `"Pro Audio"` with lock-free SPSC ring buffers and zero heap allocation or mutex locks inside audio callbacks.

### Studio DSP Suite *(Hard Bit-Perfect Bypass)*
- **Audio Upscaling Engine**: **Linear Phase** uses synchronous FFT windowed-sinc resampling (`rubato::Fft<f64>`), while **Minimum Phase** uses a true causal **256-branch polyphase minimum-phase FIR interpolator** (real-cepstrum Hilbert phase reconstruction, zero pre-ringing). Supports **Off (Bit-Perfect)**, **Integer Multiple (2× / 4×)**, or **Fixed Target Rate** (clamped automatically to your DAC's supported rates), with selectable **Steep (Blackman-Harris)** / **Gentle (Hann)** roll-off.
- **PCM → DSD Sigma-Delta Modulator**: 5th/7th-order CRFB `f64` modulator outputting `DSD64 / DSD128 / DSD256` (Native DSD on ASIO or DoP v1.1).
- **Convolution Engine**: uniformly partitioned FFT Overlap-Save (`f64`, `rustfft 6.4`, `hound 3.5`) supporting mono, stereo, and 4-channel true-stereo `.wav` Impulse Responses (REW, Acourate, AutoEQ) with automatic IR resampling.
- **BS2B Headphone Crossfeed**: pure-Rust `f64` Bauer Stereophonic-to-Binaural filter with `Off`, `Default (700 Hz / 4.5 dB)`, `Chu Moy (700 Hz / 6.0 dB)`, `Jan Meier (650 Hz / 9.5 dB)`, and `Custom` modes.
- **10-Band Parametric EQ** (`f64` biquad filters) with Preamp gain and **AutoEQ `.txt` import/export**.
- **Headroom & Real-Time Clipping Detector**: configurable headroom (`0` to `-6 dB`) to prevent inter-sample peaks (ISP), paired with lock-free peak dBFS metering and a resettable Clip Warning indicator.
- **ReplayGain & TPDF Dithering**: Track / Album / Off loudness scaling and zero-allocation ±1 LSB TPDF dither when reducing bit depth.
- **Hard Bypass Switch**: guarantees an unmodified Bit-Perfect path whenever DSP is bypassed.

### Signal Path & Spectral Analysis
- **Real-Time Signal Path Inspector**: traces every live stage from source file to DAC hardware with clear **Bit-Perfect** (`#34D399`), **Enhanced** (`#60A5FA`), or **Shared** status plus active badges (`RAM Cached`, `64-bit Volume`, `Headroom`, `Convolution`, `BS2B`, `ASIO`).
- **Live FFT Spectrum Analyzer**: 64 log-spaced frequency bands computed with `rustfft 6.4` and streamed over a binary Tauri IPC channel (~45 fps).
- **Offline Spectrogram Inspector**: inspect the true frequency ceiling of any track to spot fake or transcoded "lossless" files.

### Audiophile Library & Listening Experience
- **Fast SQLite v3 Indexing**: `rusqlite 0.44` (WAL mode) with automatic schema migration and `.bak-v<N>` backup, `lofty 0.26` metadata/artwork extraction, and `notify 9.0` live folder watching.
- **Background Loudness & DR Scanner**: computes EBU R128 LUFS / ReplayGain 2.0, precision **True Peak (`dBTP`)** via `ebur128`, and **Dynamic Range (`DR`)** scores in a cancellable background worker, displaying subtle `DR` badges alongside format metadata.
- **Built-in Tag & Cover Art Editor**: edit tags (`Title`, `Artist`, `Album Artist`, `Album`, `Composer`, `Year`, `Genre`, `Track/Disc #`, `Embedded Lyrics`) and embed album artwork via `lofty`, with read-only protection for virtual `.cue`/`.iso` tracks.
- **Multi-Version Album Grouping**: groups multiple editions of the same album (e.g., `16/44 CD`, `24/96 Remaster`, `DSD64`) with a quick edition switcher inside the Album view.
- **Focus Filters & Smart Playlists**: combine Codec, Bit Depth, Sample Rate, DR range, Year, Genre, Favorites, and Play Count filters and save them as auto-updating Smart Playlists.
- **PDF Booklet Viewer**: automatically detects `.pdf` booklets in album folders (`Booklet/`, `Scans/`) for one-click viewing via the system reader.
- **`.m3u` / `.m3u8` Playlists**: full UTF-8 import and export with relative and absolute path resolution.
- **Local Play History & Listening Stats**: tracks plays and listening totals locally inside SQLite (never sent anywhere).
- **Virtualized 60 fps Lists & Alphabet Rail**: `@tanstack/react-virtual` paired with an auto-hiding Alphabet Rail supporting Vietnamese diacritic normalization.
- **Immersive Now Playing & Fullscreen Lyrics**: blurred cover-art backdrop, wide live spectrum, auto-dimming chrome in OS Fullscreen, centered artwork when no lyrics exist, scrollbar-free synced `.lrc` / word-by-word **Enhanced LRC** (`<mm:ss.xx>`) with **luminous leading-edge sweep glow**, and an opt-in manual **Fetch `.lrc`** button that saves sidecars locally beside the audio file.
- **Minimalist Linear-Inspired UI**: matte obsidian palette (`#0A0B0D` / `#111317` / `#818CF8`), `cmdk` Command Palette (`Ctrl+K`), separated `vaul` drawers (Audio Output & DSD, DSP Studio, Signal Path & Spectrogram, Lyrics & Queue, Tag Editor), `sonner` status toasts, and consistent `lucide-react` (`strokeWidth={1.5}`) icons.

### Windows System Integration
- **Windows SMTC (`SystemMediaTransportControls`)**: syncs track title, artist, album, artwork, and timeline with hardware media keys, Bluetooth headsets, and the Windows 11 media flyout.
- **File Associations, Open With & Drag-and-Drop**: registers `.flac`, `.wav`, `.alac`/`.m4a`, `.aiff`/`.aif`, `.dsf`, `.dff`, `.wv`, `.iso`, `.mp3`, `.ogg`, `.opus`, and `.cue`; integrates `tauri-plugin-single-instance` so double-clicking in Explorer or dropping files/folders into Vesper plays or scans immediately.
- **System Tray & Opt-In Update Checker**: monochrome HiDPI tray menu plus a manual **Check Updates** button against GitHub Releases (`huynguyen020705/vesper`).

---

## Audio Pipeline Architecture

```text
  ┌─────────────────────────────────┐
  │ Local File / .cue / .wv / .iso  │
  └────────────────┬────────────────┘
                   ▼
  ┌─────────────────────────────────┐     Decoder / DSP Thread
  │ Symphonia · WavPack · SACD ISO  │     (Optional Memory Play
  │ Multi-Stage DSD-to-PCM / DoP    │      RAM cache + gapless)
  └────────────────┬────────────────┘
                   ▼
  ┌─────────────────────────────────┐     Hard bypass when Bit-Perfect
  │ Headroom · ReplayGain · 10B EQ  │     (0 dB / DSP off)
  │ Convolution IR · BS2B Crossfeed │
  │ Rubato FFT · PCM→DSD · TPDF     │
  │ 64-bit Float Dithered Volume    │
  └───────┬─────────────────┬───────┘
          │                 │
          │                 └──────────►  rustfft 64-band + Peak/Clip
          ▼                               (binary Tauri IPC · ~45 fps)
  ┌─────────────────────────────────┐                 │
  │ Lock-Free SPSC RingBuf (600 ms) │                 ▼
  └────────────────┬────────────────┘     React Canvas Visualizers
                   ▼
  ┌─────────────────────────────────┐     Real-Time Audio Thread
  │ WASAPI Exclusive (up to 768kHz) │     (MMCSS "Pro Audio",
  │ ASIO Native DSD64–512 / 768kHz  │      zero heap alloc)
  │ WASAPI Shared (safe fallback)   │
  └────────────────┬────────────────┘
                   ▼
  ┌─────────────────────────────────┐
  │       USB DAC / Audio Out       │
  └─────────────────────────────────┘
```

---

## Download & Installation

Download the latest Windows x64 release from [**GitHub Releases**](https://github.com/huynguyen020705/vesper/releases/latest):

| File | Type | Notes |
| --- | --- | --- |
| `Vesper_0.4.9_x64-setup.exe` | **NSIS Installer** | Recommended for most users |
| `Vesper_0.4.9_x64_en-US.msi` | **MSI Installer** | Standard Windows Installer package |
| `Vesper_0.4.9_x64_portable.zip` | **Portable Archive** | Unzip and run `vesper.exe` without installing |
| `SHA256SUMS.txt` | **Checksums** | SHA-256 verification hashes for all release binaries |

> **System Requirements:** Windows 10/11 (64-bit) with WebView2 Runtime (pre-installed on Windows 11 and modern Windows 10). An external USB DAC / ASIO driver is optional for high-rate PCM (up to 768 kHz) or Native DSD64–DSD512 playback. Existing SQLite libraries migrate automatically to v3 with a `.bak-v<N>` backup saved alongside the database.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause |
| `←` / `→` | Seek −5s / +5s |
| `Shift + ←` / `Shift + →` | Previous / Next track |
| `Ctrl + K` | Open Command Palette |
| `Ctrl + B` | Toggle Local Auto-DJ |
| `N` | Toggle Now Playing view |
| `F` | Toggle Fullscreen *(inside Now Playing)* |
| `E` | Toggle WASAPI Exclusive / Shared mode |
| `M` | Mute / Unmute *(Shared mode)* |
| `O` | Open Audio Output, Memory Play & DSD drawer |
| `S` | Open Signal Path & Spectrogram drawer |
| `G` | Open DSP Studio drawer (EQ / Headroom / Convolution / BS2B) |
| `L` | Open Synced Lyrics drawer |
| `Q` | Open Queue drawer |
| `Esc` | Close Palette / Drawer / Exit Fullscreen / Close Now Playing |

---

## Building from Source

### Prerequisites
- **Windows 10/11 (x64)**
- **Node.js 20+** and `npm`
- **Rust 1.89+** (`rustup`)
- **Microsoft Edge WebView2 Runtime**

### Commands

```powershell
# Install frontend dependencies
npm install

# Run in development mode (audio DSP/resampling deps compile at opt-level = 3)
npm run tauri dev

# Run Rust audio, DSP, format & library test suite (all tests pass on CI too)
cd src-tauri
cargo test

# Run strict lint check
cargo clippy --all-targets -- -D warnings

# Build release executable and NSIS/MSI installers
cd ..
npm run tauri build
```

Built artifacts appear in:
- `src-tauri/target/release/vesper.exe`
- `src-tauri/target/release/bundle/nsis/`
- `src-tauri/target/release/bundle/msi/`

---

## Tech Stack

- **Shell:** Tauri v2 (`2.13`)
- **Backend / Audio:** Rust 2024 · `symphonia 0.6` · `symphonia-opus 0.1` · `wasapi 0.28` · `windows 0.62` (COM `IASIO` + WinRT SMTC) · `rubato 5.1` · `ringbuf 0.6` · `rustfft 6.4` · `hound 3.5` · `wavicle 0.2` · `ebur128 0.1` · `lofty 0.26` · `rusqlite 0.44` · `notify 9.0` · `ureq 3.6`
- **Frontend:** React 19 · TypeScript · Vite 7 · Tailwind CSS v4 · Zustand · `@tanstack/react-virtual`
- **UI System:** `shadcn/ui` (Radix Primitives) · `lucide-react` · `cmdk` · `sonner` · `vaul`

---

## License

Released under the [MIT License](LICENSE). © 2026 [Huy Nguyen](https://github.com/huynguyen020705).
