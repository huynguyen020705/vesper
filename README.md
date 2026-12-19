<div align="center">

<img src="src/assets/vesper-logo.png" width="96" alt="Vesper Logo" />

# Vesper

**Bit-Perfect Local Audiophile Music Player for Windows**

[![Release](https://img.shields.io/github/v/release/huynguyen020705/vesper?style=flat-square&color=818CF8)](https://github.com/huynguyen020705/vesper/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0A0B0D?style=flat-square&logo=windows&logoColor=F3F4F6)](#download--installation)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-WASAPI%20Exclusive-34D399?style=flat-square&logo=rust&logoColor=white)](#audio-pipeline-architecture)
[![React](https://img.shields.io/badge/React-19-60A5FA?style=flat-square&logo=react&logoColor=white)](#tech-stack)
[![License](https://img.shields.io/badge/license-MIT-8A8F98?style=flat-square)](LICENSE)

[Download](#-download--installation) · [Features](#-key-features) · [Architecture](#-audio-pipeline-architecture) · [Shortcuts](#-keyboard-shortcuts) · [Build from Source](#-building-from-source)

</div>

---

## Overview

**Vesper** is a lightweight, minimalist local music player for Windows designed around two non-negotiable goals: **absolute audio fidelity** and a **distraction-free listening experience**.

Unlike Electron or browser-based players that route audio through Web Audio API or HTML5 `<audio>`, **100% of Vesper's decoding, resampling, DSP, spectral analysis, and hardware output runs natively in Rust**. The React 19 interface communicates over Tauri v2 IPC solely for control, metadata, and visual telemetry—styled in a crisp, Linear-inspired matte obsidian theme.

---

## Key Features

### Audio Engine & Format Support
- **100% Native Rust Decoding** via `symphonia 0.6` and `symphonia-opus`: **FLAC, WAV, ALAC, AIFF, MP3, OGG Vorbis, and Opus**.
- **Native DSD Playback** (`.dsf` / `.dff`) supporting **DoP v1.1** (`0x05`/`0xFA` markers) and high-quality **64-tap FIR DSD-to-PCM** conversion.
- **Gapless Playback** with background track pre-buffering for seamless album transitions.
- **CUE Sheet Support**: automatically detects `.cue` files and exposes embedded tracks as playable virtual entries.

### Windows WASAPI Output
- **WASAPI Exclusive Mode (Event-Driven)** via `wasapi 0.28` with automatic hardware sample-rate & bit-depth matching.
- **Device Probing & Safety**: validates formats with `is_format_supported` before opening streams, retries `AUDCLNT_E_DEVICE_IN_USE` cleanly, and falls back safely to **WASAPI Shared Mode** when needed.
- **Low-Jitter Real-Time Thread**: scheduled under Windows MMCSS `"Pro Audio"` with zero heap allocation or heavy mutex locks inside the audio callback.
- **Configurable Buffer Size** and graceful **hot-unplug USB DAC recovery**.

### Upscaling & DSP (with Hard Bit-Perfect Bypass)
- **Audio Upscaling Engine** powered by synchronous FFT windowed-sinc resampling (`rubato::Fft<f64>`):
  - **Off (Bit-Perfect)** — completely bypasses the resampler.
  - **Integer Multiple (2× / 4×)** — family-locked upsampling (44.1 → 88.2 / 176.4 kHz; 48 → 96 / 192 kHz).
  - **Fixed Target Rate** — targets up to 384 kHz and automatically clamps to the highest rate supported by your active DAC.
  - Selectable **Linear Phase / Minimum Phase** and **Steep / Gentle** roll-off filters.
- **TPDF Dithering** (zero-allocation ±1 LSB) when reducing bit depth.
- **10-Band Parametric EQ** (`f64` biquad filters) with Preamp gain and **AutoEQ `.txt` import/export**.
- **ReplayGain**: Track / Album / Off.
- **Hard Bypass Switch**: guarantees an unmodified Bit-Perfect path whenever DSP is disabled.

### Signal Path & Spectral Analysis
- **Real-Time Signal Path Inspector**: shows every live stage from source file to DAC hardware with clear **Bit-Perfect** (`#34D399`), **Enhanced** (`#60A5FA`), or **Shared** classification.
- **Live FFT Spectrum Analyzer**: 64 log-spaced frequency bands computed with `rustfft 6.4` and streamed over a binary Tauri IPC channel (~45 fps).
- **Offline Spectrogram Inspector**: inspect the true frequency ceiling of any file to spot fake or transcoded "lossless" tracks.

### Library & Listening Experience
- **Fast Local Indexing**: `rusqlite` (WAL SQLite) + `lofty` metadata/cover art extraction + `notify` live folder watching across multiple music directories.
- **Browsing Views**: Albums, Artists, Folders (true directory tree), Playlists, and Favorites.
- **Virtualized 60 fps Lists** (`@tanstack/react-virtual`) with an **auto-hiding Alphabet Rail** that pops in on scroll or edge hover (including Vietnamese diacritic normalization).
- **Immersive Now Playing & Fullscreen Mode**: blurred cover-art backdrop, wide live spectrum, auto-dimming chrome in OS Fullscreen, centered artwork when no lyrics exist, and **scrollbar-free synced lyrics** supporting line-level `.lrc` and word-by-word **Enhanced LRC** (`<mm:ss.xx>`).
- **Minimalist Tooling**: `cmdk` Command Palette (`Ctrl+K`), slide-out `vaul` drawers separated by concern (Audio Output, EQ, Signal Path & Spectrogram, Lyrics & Queue), `sonner` status toasts, and consistent `lucide-react` iconography.

---

## Audio Pipeline Architecture

```text
  ┌──────────────────────────┐
  │  Local File / .cue / DSD │
  └────────────┬─────────────┘
               ▼
  ┌──────────────────────────┐     Decoder / DSP Thread
  │  symphonia / DSD / FIR   │     (gapless pre-buffer)
  └────────────┬─────────────┘
               ▼
  ┌──────────────────────────┐     Hard bypass when Bit-Perfect
  │  ReplayGain · 10-band EQ │     (off by default)
  │  Rubato FFT · TPDF Dither│
  └──────┬────────────┬──────┘
         │            │
         │            └──────────────►  rustfft 64-band Side-Tap
         ▼                              (binary Tauri IPC · ~45 fps)
  ┌──────────────────────────┐                    │
  │  Lock-Free SPSC RingBuf  │                    ▼
  │  (600 ms / 150 ms prefill)          React Canvas Visualizers
  └────────────┬─────────────┘
               ▼
  ┌──────────────────────────┐     Real-Time Audio Thread
  │  WASAPI Exclusive/Shared │     (MMCSS "Pro Audio", zero alloc)
  └────────────┬─────────────┘
               ▼
  ┌──────────────────────────┐
  │    USB DAC / Audio Out   │
  └──────────────────────────┘
```

---

## Download & Installation

Download the latest Windows x64 build from [**GitHub Releases**](https://github.com/huynguyen020705/vesper/releases/latest):

| File | Type | Notes |
| --- | --- | --- |
| `Vesper_0.1.0_x64-setup.exe` | **NSIS Installer** | Recommended for most users |
| `Vesper_0.1.0_x64_en-US.msi` | **MSI Installer** | Standard Windows Installer package |
| `Vesper_0.1.0_x64_portable.zip` | **Portable Archive** | Unzip and run `vesper.exe` without installing |
| `SHA256SUMS.txt` | **Checksums** | SHA-256 verification hashes for all release binaries |

> **System Requirements:** Windows 10/11 (64-bit) with WebView2 Runtime (pre-installed on Windows 11 and modern Windows 10). A USB DAC supporting 192–384 kHz is optional for high-rate WASAPI Exclusive playback.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause |
| `←` / `→` | Seek −5s / +5s |
| `Shift + ←` / `Shift + →` | Previous / Next track |
| `Ctrl + K` | Open Command Palette |
| `N` | Toggle Now Playing view |
| `F` | Toggle Fullscreen *(inside Now Playing)* |
| `E` | Toggle WASAPI Exclusive / Shared mode |
| `M` | Mute / Unmute *(Shared mode)* |
| `O` | Open Audio Output & Upscaling drawer |
| `S` | Open Signal Path & Spectrogram drawer |
| `G` | Open Parametric EQ drawer |
| `L` | Open Synced Lyrics drawer |
| `Q` | Open Queue drawer |
| `Esc` | Close Palette / Drawer / Exit Fullscreen / Close Now Playing |

---

## Building from Source

### Prerequisites
- **Windows 10/11 (x64)**
- **Node.js 20+** and `npm`
- **Rust 1.87+** (`rustup`)
- **Microsoft Edge WebView2 Runtime**

### Commands

```powershell
# Install frontend dependencies
npm install

# Run in development mode (audio DSP/resampling deps compile at opt-level = 3)
npm run tauri dev

# Run Rust audio & library test suite
cd src-tauri
cargo test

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
- **Backend / Audio:** Rust 2024 · `symphonia 0.6` · `wasapi 0.28` · `rubato 5.1` · `ringbuf 0.6` · `rustfft 6.4` · `lofty 0.26` · `rusqlite 0.44` · `notify 9.0`
- **Frontend:** React 19 · TypeScript · Vite 7 · Tailwind CSS v4 · Zustand · `@tanstack/react-virtual`
- **UI System:** `shadcn/ui` (Radix Primitives) · `lucide-react` · `cmdk` · `sonner` · `vaul`

---

## License

Released under the [MIT License](LICENSE). © 2026 [Huy Nguyen](https://github.com/huynguyen020705).
