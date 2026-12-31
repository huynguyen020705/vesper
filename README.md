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

[Download](#download--installation) · [Screenshots](#screenshots) · [Features](#key-features) · [Architecture](#audio-pipeline-architecture) · [Shortcuts](#keyboard-shortcuts) · [Releases](#release-highlights) · [Build](#building-from-source)

</div>

---

## Screenshots

<p align="center">
  <img src="docs/screenshots/01-albums-library.png" alt="Vesper Albums Library with live FFT spectrum and Bit-Perfect Player Bar" width="100%" /><br />
  <sub><b>Albums Library</b> — Virtualized cover grid across FLAC, DSD, WavPack, SACD ISO, ALAC, WAV, and Opus with live FFT & Bit-Perfect status bar</sub>
</p>

<p align="center">
  <img src="docs/screenshots/08-now-playing-lyrics.png" alt="Immersive Now Playing with Enhanced LRC karaoke sweep glow and wide FFT spectrum" width="100%" /><br />
  <sub><b>Immersive Now Playing</b> — Blurred cover backdrop, wide 48-bar live FFT spectrum, and word-by-word Enhanced LRC karaoke glow</sub>
</p>

### Library & Discovery

<table align="center">
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/02-album-detail.png" alt="Album Detail with multi-version editions and PDF booklet" /><br />
      <sub><b>Album Detail</b> — Multi-version editions (<code>FLAC 24/192</code> · <code>DSD128</code>), DR badge, and PDF booklet</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/03-artists.png" alt="Artists directory" /><br />
      <sub><b>Artists</b> — Fast SQLite-backed artist directory with artwork & album counts</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/04-folders.png" alt="Folder tree browser" /><br />
      <sub><b>Folders</b> — Native directory tree mirroring your watched local drives</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/05-playlists-smart.png" alt="Playlists and Smart Playlists" /><br />
      <sub><b>Playlists & Smart Playlists</b> — Manual lists plus auto-updating rule-based collections</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/06-all-tracks-focus.png" alt="All Tracks with Focus Filters" /><br />
      <sub><b>All Tracks & Focus Filters</b> — Virtualized 60fps table filtered by Hi-Res, DR score & codec</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/07-history-stats.png" alt="Local Play History and Listening Stats" /><br />
      <sub><b>History & Stats</b> — 100% local play counts, codec breakdown & recent history</sub>
    </td>
  </tr>
</table>

### Audio Engine & Studio DSP

<table align="center">
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/09-audio-output-drawer.png" alt="Audio Output, WASAPI Exclusive, and Memory Play settings" /><br />
      <sub><b>Audio Output & Memory Play</b> — WASAPI Exclusive / ASIO (Beta), up to 768 kHz probe & RAM preloading</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/10-upscaling-dsd-drawer.png" alt="Upscaling, DSD transport, and Sigma-Delta modulator settings" /><br />
      <sub><b>Upscaling & DSD</b> — DoP v1.1 / Native DSD, PCM→DSD Sigma-Delta, Linear & Minimum Phase filters</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/12-dsp-studio-drawer.png" alt="DSP Studio with 10-band Parametric EQ and Headroom guard" /><br />
      <sub><b>DSP Studio</b> — Hard Bit-Perfect Bypass, 10-band <code>f64</code> EQ, AutoEQ import/export, IR & BS2B</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/13-signal-path-spectrogram.png" alt="Signal Path node inspector and peak telemetry" /><br />
      <sub><b>Signal Path Inspector</b> — Real-time stage verification, RAM cache status & peak/clip meter</sub>
    </td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/14-offline-spectrogram.png" alt="Offline full-track Hi-Res spectrogram inspector" width="88%" /><br />
  <sub><b>Offline Spectrogram Inspector</b> — Full-track frequency ceiling analysis to verify genuine Hi-Res / lossless masters</sub>
</p>

### Queue, Local Auto-DJ & Tools

<table align="center">
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/15-queue-auto-dj.png" alt="Split Up Next and Auto-DJ Queue" /><br />
      <sub><b>Queue</b> — Clear separation of manual <code>Up Next</code> and generated <code>AUTO</code> tracks</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/16-auto-dj-config.png" alt="Local Auto-DJ configuration drawer" /><br />
      <sub><b>Local Auto-DJ</b> — 100% offline SQLite curation, anti-repeat rules & similarity scoring</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/17-tag-editor-drawer.png" alt="Built-in Tag and Cover Art Editor" /><br />
      <sub><b>Tag & Cover Art Editor</b> — Direct <code>lofty</code> metadata, lyrics & front cover editing</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/18-command-palette.png" alt="Command Palette Ctrl+K" /><br />
      <sub><b>Command Palette (<code>Ctrl+K</code>)</b> — Instant keyboard control for DAC, DSP, library & updates</sub>
    </td>
  </tr>
</table>

### Windows 11 Tray & Taskbar Dynamic Island

<p align="center">
  <img src="docs/screenshots/11-tray-island-settings.png" alt="Close-to-Tray and Taskbar Dynamic Island settings" width="86%" /><br />
  <sub><b>Tray & Island Settings</b> — Close behavior, visibility mode, compact display, hover expand, width & position reset</sub>
</p>

<p align="center">
  <img src="docs/screenshots/19-taskbar-island.png" alt="Vesper Taskbar Dynamic Island Compact and Hover Expand states" width="100%" /><br />
  <sub><b>Taskbar Dynamic Island</b> — TranslucentTB-safe Windows 11 pill showing synced lyrics, Mini FFT, inverse-album adaptive hover theme & lightning progress sweep</sub>
</p>

---

## Overview

**Vesper** is a **100% local, minimalist audiophile music player for Windows** built around two non-negotiable goals: **bit-perfect audio fidelity** and a **distraction-free listening experience**.

Unlike Electron or browser-based players that route audio through Web Audio API or HTML5 `<audio>`, **100% of Vesper's decoding, resampling, convolution, DSP, spectral analysis, and hardware output executes natively in Rust**. Vesper stays **offline by default**—no streaming services, no UPnP/DLNA, no cloud accounts, and zero telemetry. Only two strictly opt-in, user-triggered HTTPS actions exist: saving a local `.lrc` sidecar from LRCLIB and checking GitHub Releases for SHA-256-verified updates.

---

## Key Features

### Pure Rust Bit-Perfect Audio Engine & Local Formats
- **Native Rust Decoding** (`symphonia 0.6` + `symphonia-opus`): **FLAC, WAV, ALAC, AIFF, MP3, OGG Vorbis, and Opus**.
- **WavPack (`.wv`)**: lossless PCM (`wavicle 0.2`) and **uncompressed WavPack 5 DSD (mode 0)**.
- **SACD ISO (`.iso`)**: parses `SACDMTOC` directly into playable virtual tracks for **uncompressed DSD streams only** (`is_dst == false` or `DSTCoded == 0`). DST-compressed frames are not supported yet and report a clear `AudioError::UnsupportedDst` toast. Supports stereo and **ITU-R BS.775 5.0/5.1 → 2.0** downmix.
- **DSD Playback (`.dsf` / `.dff`)**: **ASIO Native DSD64–DSD512**, **DoP v1.1** (`0x05`/`0xFA` markers), and a **3-stage cascaded polyphase / half-band DSD-to-PCM decimator** with selectable low-pass cutoff (`24 / 30 / 50 kHz`), PCM target (`88.2 / 176.4 / 352.8 kHz`), and gain compensation (`+0 / +6 dB`).
- **WASAPI Exclusive (Event-Driven)** up to **`705.6 / 768 kHz`** + safe **WASAPI Shared** fallback + **hot-unplug USB DAC recovery**.
- **ASIO Output Backend (Beta)** (pure-Rust x64 COM `IASIO` bridge): driver enumeration, vendor Control Panel launcher, `Int16/24/32/Float32/Float64` up to `768 kHz`, and **Native DSD64–DSD512**. *Marked Beta — prefer WASAPI Exclusive unless verified with your DAC driver.*
- **Compact Memory Play (RAM Preloading)**: caches active + gapless next track in a single compact buffer (`i16` / `i32` / `u8`) under a `512 MB / 1 GB / 2 GB` budget to eliminate disk I/O jitter (3×–6× less RAM than dual float/int buffers).
- **Exclusive / ASIO Volume Control**: `Fixed 0 dB` (bit-perfect), `Hardware Endpoint` (`IAudioEndpointVolume` / UAC2 — bit-exactness depends on your DAC circuit), or `64-bit Float Dithered Software Volume` (transparently marked `Enhanced` below `0 dB`).
- **Gapless Playback & CUE Sheets**: lock-free SPSC ring buffer (`600 ms`) running under Windows MMCSS `"Pro Audio"` with zero heap allocation or blocking mutexes inside render callbacks.

### Studio DSP Suite & Signal Verification
- **Hard Bit-Perfect Bypass**: one switch guarantees an unmodified Bit-Perfect path when DSP is off or idle.
- **Audio Upscaling Engine**:
  - **Linear Phase**: synchronous `rubato::Fft<f64>` windowed-sinc with `output_delay()` compensation and exact-length flushing.
  - **Minimum Phase**: true causal **128-branch 4-point Lagrange cubic polyphase minimum-phase FIR interpolator** (Kaiser `β = 13.5` steep / `β = 9.0` gentle, real-cepstrum Hilbert phase reconstruction) delivering `≤ −131.8 dB` THD+N, `≤ −133.9 dB` stopband/image rejection, `±0.0008 dB` passband ripple, and zero pre-ringing.
- **PCM → DSD Sigma-Delta Modulator**: 5th/7th-order CRFB `f64` modulator outputting `DSD64 / DSD128 / DSD256` (Native DSD on ASIO or DoP v1.1).
- **Partitioned FFT Convolution**: overlap-save `f64` (`rustfft 6.4`, `hound 3.5`) supporting mono, stereo, and 4-channel true-stereo `.wav` IRs with automatic IR resampling.
- **BS2B Headphone Crossfeed**: `Off`, `Default (700 Hz / 4.5 dB)`, `Chu Moy (700 Hz / 6.0 dB)`, `Jan Meier (650 Hz / 9.5 dB)`, and `Custom`.
- **10-Band Parametric EQ** (`f64` biquad) with Preamp gain and **AutoEQ `.txt` import/export**.
- **Headroom (`0` to `-6 dB`) & Real-Time Clip Detector**, **ReplayGain** (`Track / Album / Off`), and **TPDF Dither** (`±1 LSB`).
- **Signal Path Inspector, 64-Band Live FFT (~45 fps) & Offline Spectrogram**: trace every live stage (`Bit-Perfect` `#34D399`, `Enhanced` `#60A5FA`, `Shared`) and verify true frequency ceilings of lossless tracks.

### Audiophile Library & Local Auto-DJ
- **Fast SQLite v3 Indexing**: WAL mode with automatic migrations and `.bak-v<N>` backup, `lofty 0.26` metadata/artwork caching (strictly scoped to `$APPCACHE/covers/**`), and `notify 9.0` live folder watching.
- **60 fps Virtualized Library & Smart Grouping**: `@tanstack/react-virtual` lists/grids, **Vietnamese-diacritic-aware Alphabet Rail**, **Union-Find split-album consolidation**, persistent active menu & sort, and zero-re-render **scroll position restoration** on Back (`Esc` / Mouse Back button).
- **EBU R128 Loudness, True Peak & DR Meter**: cancellable background worker computing ReplayGain 2.0, precision `dBTP`, and `DR` badges.
- **Tag & Cover Art Editor**, **Multi-Version Album Editions**, **Focus Filters & Smart Playlists**, **PDF Booklet** launcher, **`.m3u` / `.m3u8` Import & Export**, and local **Play History & Listening Stats**.
- **100% Offline Local Auto-DJ**: lightweight `SplitMix64` PRNG directly on SQLite with 5 sources (`All Library`, `Favorites`, `Smart Playlist`, `Playlist`, `Folder`) + quick `Hi-Res / DSD / DR ≥ 10` filters, 5 selection modes (`Balanced`, `Prefer Favorites`, `Rediscover`, `Recently Added`, `High Dynamic Range`), `Track` / `Album` units, 4-tier anti-repeat relaxation, Local Similarity scoring, **Same Sample Rate Family (`44.1k / 48k`)** DAC relay guard, manual `USER` / `AUTO` queue priority, and deterministic `Shuffle` caching for gapless preload.

### Listening UX & Windows 11 Integration
- **Immersive Now Playing & Fullscreen Karaoke Lyrics**: blurred cover-art backdrop, wide live spectrum, auto-dimming chrome, scrollbar-free `.lrc` & word-by-word **Enhanced LRC** (`<mm:ss.xx>`) with **luminous leading-edge sweep glow**, plus optional manual **Fetch `.lrc`** sidecar saver.
- **Close-to-Tray & Win11 Taskbar Dynamic Island**:
  - Configurable close (`X`) behavior (`When Playing` / `Always Hide to Tray` / `Exit Vesper`) and Island visibility (`When Minimized to Tray` / `Always Visible` / `Off`).
  - Dedicated transparent Win32 overlay (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) positioned over `Shell_TrayWnd` (no `SetParent`) — **TranslucentTB-safe**, DPI-aware (`100% / 125% / 150%`), horizontally draggable with persisted `offsetXPx` + **Reset Position**, idle-sleeping Z-order watcher, and auto-hide on Fullscreen / auto-hidden Taskbar.
  - **38px Compact Pill** (cover art + status dot, Synced Lyrics w/ Track Info fallback & marquee, 10-bar Mini FFT, `Prev / Play-Pause / Next`, 2px progress bar) that **expands upward to 116px on hover** (bottom-anchored) with seekbar, quality badge, Lyrics/Track toggle, Shuffle/Auto-DJ cycle, Settings & Restore buttons, plus native Win32 right-click menu.
- **Command Palette (`Ctrl+K`)**, **Windows SMTC** media flyout & hardware keys, **12 File Associations** + Single-Instance Open With + Drag-and-Drop, **System Tray**, **100% offline bundled fonts** (`Inter` & `JetBrains Mono`), and **one-click SHA-256-verified updater**.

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
  │ Polyphase / FFT · PCM→DSD · TPDF│
  │ 64-bit Float Dithered Volume    │
  └───────┬─────────────────┬───────┘
          │                 │
          │                 └──────────►  rustfft 64-band + Peak/Clip
          ▼                               (per-window IPC · ~45 fps)
  ┌─────────────────────────────────┐                 │
  │ Lock-Free SPSC RingBuf (600 ms) │                 ▼
  └────────────────┬────────────────┘     Main App / Taskbar Island FFT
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
| `Vesper_0.4.22_x64-setup.exe` | **NSIS Installer** | Recommended for most users |
| `Vesper_0.4.22_x64_en-US.msi` | **MSI Installer** | Standard Windows Installer package |
| `Vesper_0.4.22_x64_portable.zip` | **Portable Archive** | Unzip and run `vesper.exe` without installing |
| `SHA256SUMS.txt` | **Checksums** | SHA-256 verification hashes for all release binaries |

> **System Requirements:** Windows 10/11 (64-bit) with WebView2 Runtime (pre-installed on Windows 11 and modern Windows 10). An external USB DAC / ASIO driver is optional for high-rate PCM (up to 768 kHz) or Native DSD64–DSD512 playback. Existing SQLite libraries migrate automatically to v5 with a `.bak-v<N>` backup saved alongside the database.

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
| `M` | Mute / Unmute *(Shared, Hardware & 64-bit Software Volume)* |
| `O` | Open Audio Output, Memory Play, DSD & **Tray & Island** drawer |
| `S` | Open Signal Path & Spectrogram drawer |
| `G` | Open DSP Studio drawer (EQ / Headroom / Convolution / BS2B) |
| `L` | Open Synced Lyrics drawer |
| `Q` | Open Queue / Auto-DJ drawer |
| `Esc` / Mouse Back | Close Palette / Drawer / Exit Fullscreen / Navigate Back |

---

## Release Highlights

### v0.4.22 — Exclude from Auto-DJ, Resilience, SACD Framing & Background Efficiency
- **Exclude from Auto-DJ (SQLite v5):** Added per-track and per-album exclusion (`exclude_from_auto_dj` column + `idx_tracks_exclude_auto_dj`, automatic `.bak-v4` migration backup, preserved across rescans), strict filtering across both `Track` and `Album` Auto-DJ units, immediate removal of matching upcoming Auto-DJ entries (`PlayQueue::remove_upcoming_auto_dj_by_ids`), ContextMenu / Album Detail toggles and `Ban` badges, and a collapsible **Excluded Tracks** list with **Restore** buttons inside the Auto-DJ drawer.
- **Data Safety, Hardware Resilience & SACD:** Updated `LibraryDb::prune_missing_files()` to release the DB lock before filesystem checks and protect tracks under offline `watched_folders` (USB HDD / NAS); added orphan `.cue` virtual track cleanup on rescan when a `.cue` sheet is removed while backing audio remains; added `LostSession` recovery so `Resume` / `SeekMs` restore the exact audible position after USB DAC hot-unplug/reconnect; implemented strict Scarlet Book 2048-byte sector header extraction (`extract_scarlet_book_sector_audio`) and `SACDTTxt` `u16` BE offset-table title parsing; hardened global shortcuts with modifier/modal/drawer guards and smart `M` mute/unmute across `WasapiShared`, `HardwareEndpoint`, and `Software64BitDithered`.
- **Performance, Idle CPU & Gapless:** Switched idle/paused `vesper-audio-orch` to zero-wakeup `crossbeam_channel::select!` with adaptive `4..=12 ms` ringbuf backpressure; added `try_preload_track_abortable` to cancel stale foreground Memory Play preloads on rapid track changes; updated `vesper-fft-stream` to park on `fft_wake.wait()` with shutdown checks; initialized Taskbar Island `islandVisible` to `false` synced via `ui://island-visibility`; added `DEVICE_RATE_CACHE` invalidated on `DeviceNotification`; added incremental folder cover art sync without Force Rescan; hoisted `Intl.Collator` out of sort loops; enabled same-rate 16-bit ↔ 24-bit gapless swaps without tearing down the DAC stream.

### v0.4.21 — DSP/Decoder Accuracy, Performance, Security & UI Polish
- **Audio, DSP & Decoders:** Added IR sample-rate gain compensation (`info.sample_rate / target_rate`) in `PartitionedConvolver::from_config()` preserving unity DC gain across resampled IRs; added zero-alloc DoP v1.1 silence (`fill_silence_or_dop` / `sync_dop_phase`) across all 4 WASAPI silence sites with frame-aligned initial priming; fixed 4 WavPack issues (`rate_shift` & multi-channel non-final DSD block assembly, compact `CompactWvPcm` eliminating dual buffers and the 32-bit float `-48 dB` mismatch, `.cue` windowing, `is_memory_cached() -> true`); fixed SACD ISO premature EOF via `pending_dsd` carry-over; upgraded `DsdDecoder` with 64 KiB `BufReader`, reusable `planar_scratch`, and `.cue` bounds; aligned `TpdfDither` quantization scale to `2^(N-1)`.
- **Logic, Metadata & UX:** Added WebP cover magic-byte detection (`image/webp`), numeric tag clearing on disk when `None`, and strict integer validation in `TagEditorDrawer`; synced DSD/SACD volume locking directly from backend `SignalPath.volumeControllable`; switched Album ReplayGain to duration-weighted linear power averaging; added instant mid-track cancellation to EBU R128/DR analysis; fixed Auto-DJ Tier 3 fall-through on 2-track pools; made `get_folder_tree()` Unicode-safe via `Path::components()`; synced SMTC timeline on `StateChanged`; added `PlaySessionTracker` requiring `≥ 30s` or `≥ 50%` real listen time for play history; fixed clipped left focus highlight edge on `SelectTrigger` and drawer scroll containers.
- **Performance, CPU & Security:** Added watched-folders-first booklet validation and 8-directory LRU `BookletDirCache`; switched `vesper-island-watcher` to adaptive `100 ms / 16 ms` hover polling; made `LibraryWatcher` block cleanly via `rx.recv()` when idle with extension/event filtering; added `patchTrack` + `library://track-updated` to avoid full 8-query refreshes on single-track edits; precomputed Auto-DJ `RecentContext` sets; rewrote offline spectrogram inspection as a streaming sliding-window pass (~1–2 MB RAM) with top-20% active-column cutoff estimation; removed unused `global-shortcut` plugin/permissions and `opener:allow-open-path`; hardened updater with stale cleanup, atomic `.part` download/rename, and SemVer 2.0 prerelease precedence.

### v0.4.20 — Album Digital Booklet Viewer (PDF & Image Scans)
- **Smart Detection & Incremental Sync:** Extended `find_album_booklet()` to detect both `.pdf` booklets (prioritized) and image-scan folders (`Booklet/`, `Digital Booklet/`, `Scans/`, `Artwork/`, case-insensitive) containing `.jpg`/`.jpeg`/`.png`/`.webp` scans, inheriting parent album booklets for multi-disc subfolders (`CD 1/`, `Disc 02/`). Added per-directory caching and lightweight incremental SQLite syncing (`get_booklet_map`, `batch_update_booklet_paths`) so adding or removing booklets updates immediately without Force Rescan.
- **Secure Binary IPC (Least-Privilege):** Added `get_booklet_info`, `read_booklet_page` (async binary `tauri::ipc::Response`, `64 MB`/page guard), and `open_booklet_external` (Rust-side `OpenerExt::open_path` with `\\?\` stripping) strictly validated against indexed SQLite `booklet_path` entries and `watched_folders` — zero changes to `assetProtocol.scope` and zero `$APPCACHE` image copying.
- **In-App `BookletViewerModal`:** Linear-dark full-screen viewer for multi-page album scans featuring natural page sorting (`1.jpg, 2.jpg, 10.jpg`), **Single / Spread** modes (page 1 solo cover), **LTR / RTL** reading order (Japanese book style), **Zoom** (`Fit` / `50%–300%`), bottom scrubber `Slider`, isolated keyboard shortcuts (`←`/`→`, `Space`, `Home`/`End`, `+`/`-`/`0`, `Esc`), and a strict **10-page LRU Blob URL cache** with automatic `URL.revokeObjectURL()` cleanup and background prefetching.

### v0.4.19 — CRFF Sigma-Delta, Bypass & Memory Play Hardening, Async Preload & Sync Fixes
- **Audio & DSP Accuracy (P0):** Guarded `should_bypass_dsp()` to route floating-point wires and bit-depth truncations (e.g. 24→16, 32→24) through `TpdfDither` while keeping user effects disabled under `hard_bypass`, and added defensive right-shifts in `pack_bit_exact()`; replaced the PCM→DSD modulator loop with a true **Silva-Steensgaard unity-STF CRFF** (Order 5/7, Legendre in-band zeros + Butterworth OBG bisection) achieving **114.7–132.5 dB** (DSD64) and **148.1–167.5 dB** (DSD128) in-band SNR at `-6 dBFS`; fixed Memory Play scaling for sub-16-bit PCM (8-bit WAV) and added `CompactSamples::PcmF32` (with automatic promotion for float WAVs) to preserve inter-sample peaks above `0 dBFS`.
- **Gapless, Preload & Library Safety (P0/P1):** Fixed separator-bounded & wildcard-escaped deletion in `remove_watched_folder()`; recovered audible tracks & preserved stashed decoders when non-live `UpdateConfig` or `Reconfigure` hits an unreached `PendingGaplessBoundary`; moved `PreloadNext` onto a cancellable background `vesper-preload` worker sharing the remaining `memory_play.max_budget_mb` budget; added `rescan_pending` coalescing and error-safe scan reset; extended incremental `mtime` skipping to `.cue` sheets and SACD `.iso` images.
- **Telemetry, Lyrics & UI Sync (P1):** Added true `fft_sample_rate` tracking (fixing compressed FFT displays under PCM→DSD / Native DSD); displayed DSD `48k` family labels (`DSD64 (48k)`) and accurate decoder names (`WavPack`, `SACD ISO`, `Symphonia`) in Signal Path; refreshed Signal Path live on Exclusive volume changes without interrupting playback; accepted AutoEQ `LS`/`HS` lines omitting `Q` (default `0.707`); guarded `fetch_and_save_lyrics` for external tracks (`id < 0`) and prevented overwriting shared `.cue`/`.iso` `.lrc` sidecars; switched `install_update` to clean `exit_app()`; added async cancellation guards in `MainView.tsx`.

### v0.4.18 — Gapless/DSP Hardening, Live Updates, Virtualized Library & Lyrics Offset
- **Audio Engine & Real-Time DSP:** Added zero-glitch live DSP updates (`DspPipeline::apply_live_config` for EQ, headroom, crossfeed, and convolution gain without stopping the audio stream) and split DSP slider persistence (`onValueChange` live / `onValueCommit` save); added `SeekMs` coalescing and lowered WASAPI `wait_for_event` timeout to `50 ms`; compensated `PartitionedConvolver`'s `2048`-frame startup latency in `process_interleaved()` and `flush()`; synchronized `PendingGaplessBoundary` with `PlayQueue` (`AudioEngineEvent::GaplessCommitted` + `committed_next_indices`) so ultra-short tracks (`< 600 ms`) and queue mutations stay aligned with audible output.
- **Correctness, Virtual Tracks & Scaling:** Fixed `CommandPalette` (`Ctrl+K`) to search the entire library before capping rendered results; preserved playback `positionMs` on active/paused tag or cover edits via `player://track-metadata-updated` and `SmtcController::set_track_with_position`; expanded external `.cue` and SACD `.iso` virtual tracks on `Open With` / drag-and-drop; fixed separator-bounded & wildcard-escaped folder queries and switched `get_folder_tree()` to single-column SQL; fixed offline spectrogram inspection to respect `.cue` / `.iso` virtual track ranges; persisted post-tag-write `modified_secs` to prevent rescan loops; parallelized background R128/DR analysis (`2–4` worker threads); row-virtualized `AlbumGrid` with `@tanstack/react-virtual`.
- **UX & Polish:** Moved Windows SMTC WinRT calls onto an async background worker (`vesper-smtc`) with update coalescing; guarded Taskbar Island event listeners for React StrictMode; replaced the 5-item playlist cap in track context menus with a scrollable **Add to Playlist** submenu; added synced lyrics `±0.25s` offset controls (atomic `[offset:...]` save for `.lrc` sidecars or in-session adjustment for embedded lyrics).

### v0.4.17 — Gapless/Convolution/DoP Polish, Batch I/O & Modular UI
- **Audio Engine & DSP:** Eliminated silence gaps during same-format gapless upsampling by skipping `DspPipeline::flush()` when transitioning between matching stream formats; added `PartitionedConvolver::flush()` to emit full IR decay tails; enabled PCM → DSD via DoP v1.1 on WASAPI Exclusive (with safe PCM fallback warning) and upgraded `SigmaDeltaModulator` with an 8× windowed-sinc pre-upsampling stage (`352.8 / 384 kHz`); added live decoder reopen on `dsd_pcm` changes, zero-alloc WASAPI `drain_before_exit` hardware padding drain, and seek-boundary recovery during the final gapless ring-buffer tail.
- **Library Performance & I/O:** Eliminated N+1 SQLite queries with chunked `get_tracks_by_ids()`, stopped continuous `config.json` writes while dragging volume sliders (`onValueCommit` persistence), cached `inspect_audio_file` across `.cue` tracks, added orphan cover-cache pruning (with a 60s preview guard), and added **`Force Full Rescan`** (`Shift+Click` Sidebar Rescan & Command Palette).
- **State Sync & UI Architecture:** Immediately syncs active track, SMTC, and queue after single or album tag/cover edits; preserves `QueueOrigin` (`User` vs `AutoDj`) in `LastSessionState`; split `MainView.tsx` into `AlbumDetailView`, `FocusFilterBar`, and `HistoryStatsView`.

### v0.4.16 — DSP/Gapless Hardening, Incremental Library Scaling & Session Restore
- **Audio & DSP Fixes:** Corrected BS2B crossfeed high-shelf transfer function to exact complementary form (`H_hi(z) = 1 - H_lo(z)`); fixed gapless same-format transitions to refresh ReplayGain, preserve Memory Play `ram_cached_bytes` across preloads, and synchronize `TrackFinished` / `position_ms` with actual ring-buffer playback drain; fixed UTF-8 mojibake (`â€”` → `—`) in engine status strings.
- **Library Performance & Idle Power:** Added incremental folder scanning (skipping unchanged standalone files by `mtime` + per-directory cover caching), migrated SQLite to `v4` with an indexed Unicode `album_norm` column (`O(log N)` album track lookup, automatic `.bak-v3` backup), unified featured-artist consolidation across Rust & UI, and converted progress/FFT background threads to `Condvar`-based deep sleep when idle.
- **UX & Polish:** Preloaded existing embedded lyrics in `TagEditorDrawer` and added batch **`Edit Album Tags`** for full albums; enabled Lyrics & Offline Spectrogram for external `Open With` / drag-and-drop files; added **`Session Restore`** (restores previous queue in **`Paused`** state at saved `position_ms` on startup); added live detail-view refresh on library edits, React StrictMode listener cleanup, and singular/plural label fixes.

### v0.4.15 — Instant Favorite Sync in Detail Views
- Fixed favorite heart state failing to update immediately in **Album Detail**, **Folder**, **Playlist**, **Smart Playlist**, and **Focus Filter** views by backing `TrackListVirtual` with a reactive `favoriteIds` set in `useLibraryStore`.
- Added a double-click propagation guard on the heart button so rapid toggling never triggers unintended track playback.

### v0.4.14 — Multi-Disc Album CD Grouping
- Added **`CD 1` / `CD 2` section dividers** (with track counts, disc durations, and per-CD **`Play CD N`** buttons) inside Album Detail for multi-disc albums.
- Added compact **`All (N CDs)` / `CD 1` / `CD 2`** filter pills in the Album Detail header and switched the primary Play button to **`Play CD N`** when a single disc is selected.
- Added resilient **`CD` / `Disc` / `Disk`** parent-folder disc-number inference in the Rust scanner & frontend helper, plus normalized multi-disc album consolidation and `(disc, track, title)` sorting in SQLite.

### v0.4.13 — Taskbar Island Comet-Tail Lightning Polish
- Refined the Taskbar Dynamic Island's leading-edge progress sweep into a **128 px exponential comet-tail wake** (`featherTailRgba` → `featherMidRgba` → `glowRgba` → bright white core) with subtle vertical edge feathering, removing the blunt cutoff while preserving full incandescent leading-edge brightness.
- Updated `docs/screenshots/19-taskbar-island.png` and added the full frontend screenshot gallery to `README.md`.

### v0.4.10 — Taskbar Island Lightning Progress & Inverse-Album Theme
- Added a lyrics-style **lightning leading edge** to the Taskbar Dynamic Island's 60fps GPU-composited progress sweep (white `2px` core, blurred vertical hotspot, multi-layer bloom, feathered trailing wake, smooth edge fade-in/fade-out, zero React re-renders per frame) and matching bloom gradient/thumb on the hover-expanded seekbar.
- Added **`src/lib/albumColor.ts`** inverse-album color engine extracting dominant hue & perceptual lightness on a `24×24` offscreen canvas (LRU-cached 64 entries): shifts chromatic covers to their complementary `H + 180°` opposite hue with inverse lightness and luminance clamping (`Y <= 0.13`) for crisp text/lightning contrast, inverts dark monochrome covers to frosted light-platinum with dark ink, and harmonizes the compact 10-bar **Mini FFT** colors.

### v0.4.9 — Close-to-Tray & Taskbar Dynamic Island
- Added configurable Close-to-Tray (`When Playing` / `Always` / `Exit`) and Island visibility (`When Minimized to Tray` / `Always` / `Off`) with `tauri-plugin-window-state` denylist for `"taskbar-island"`.
- Added TranslucentTB-safe Win32 overlay (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) anchored to `Shell_TrayWnd` across DPI scales, horizontal drag persistence + **Reset Position**, hover click-through handling, fullscreen/auto-hide suppression, native right-click menu, per-window FFT fan-out, **Tray & Island** settings tab, and Command Palette actions.

### v0.4.8 — 100% Local Offline Auto-DJ
- Added `library/auto_dj.rs` (`SplitMix64` PRNG, 5 sources, 5 selection modes, `Track` / `Album` units, 4-tier anti-repeat relaxation, Local Similarity scoring, **Same Sample Rate Family `44.1k/48k`** guard).
- Upgraded `PlayQueue` with `User` / `AutoDj` origins, *Queue Last*, `retainHistory` trimming, deterministic `Shuffle` caching, centralized `AppState` advancement (keeping SMTC metadata synced), 3-state Shuffle button, split Queue view, `Auto-DJ` drawer tab, context menu entries, and `Ctrl+B`.

<details>
<summary><b>Earlier Releases (v0.4.0 – v0.4.7)</b></summary>

- **v0.4.7:** Fixed startup blank-screen hook order regression in `MainView.tsx` and added top-level React `ErrorBoundary`.
- **v0.4.6:** Added persistent sidebar menu/sort, zero-re-render scroll restoration on Back (`Esc` / Mouse Back), and Union-Find split-album consolidation.
- **v0.4.5:** Fixed symmetric `16 px` left/right margins on the floating `PlayerBar`.
- **v0.4.4:** Fixed live FFT spectrum freeze on `PlayerBar` ↔ `NowPlayingView` transitions via monotonic `FftChannelSlot` and 200 ms debounce.
- **v0.4.3:** Fixed `ureq 3.6` Windows Schannel TLS panic (`0xc0000409`), moved HTTPS calls off UI thread, and added one-click SHA-256-verified installer updates.
- **v0.4.2:** Upgraded polyphase minimum-phase resampler (`≤ −131.8 dB` THD+N, `±0.0008 dB` ripple, `~15× RT` @ 384 kHz), hardened ASIO callbacks (`catch_unwind`, underrun accounting, 200 ms shutdown sync), honest SACD DST error handling, modular `audio/engine`, local `.woff2` fonts & tightened CSP.
- **v0.4.1:** Compact single-format Memory Play (3×–6× less RAM), true polyphase minimum-phase FIR, WASAPI integer shared volume + `HRESULT` retry matching, strict `$APPCACHE/covers/**` scope, MSRV Rust 1.89+, and GitHub Actions CI.
- **v0.4.0 (Vesper Next):** Pure-Rust COM ASIO (Beta) + Native DSD512 + 768 kHz WASAPI, Memory Play, 64-bit Volume, 3-stage DSD-to-PCM, PCM→DSD, Partitioned FFT Convolution, BS2B Crossfeed, Headroom/Clip detector, WavPack, SACD ISO, EBU R128/DR Scanner, Tag Editor, Focus Filters & Smart Playlists, `.m3u8`, PDF Booklet, Play History, Windows SMTC, File Associations & Drag-and-Drop, Enhanced LRC leading-edge glow.

</details>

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

# Run Rust audio, DSP, format, library & platform test suite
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
- **Backend / Audio:** Rust 2024 · `symphonia 0.6` · `symphonia-opus 0.1` · `wasapi 0.28` · `windows 0.62` (COM `IASIO`, WinRT SMTC, Win32 Shell/HiDPI/Gdi) · `rubato 5.1` · `ringbuf 0.6` · `rustfft 6.4` · `hound 3.5` · `wavicle 0.2` · `ebur128 0.1` · `lofty 0.26` · `rusqlite 0.44` · `notify 9.0` · `ureq 3.6`
- **Frontend:** React 19 · TypeScript · Vite 7 · Tailwind CSS v4 · Zustand · `@tanstack/react-virtual`
- **UI System:** `shadcn/ui` (Radix Primitives) · `lucide-react` · `cmdk` · `sonner` · `vaul`

---

## License

Released under the [MIT License](LICENSE). © 2026 [Huy Nguyen](https://github.com/huynguyen020705).
