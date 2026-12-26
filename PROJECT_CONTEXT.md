# Vesper — Project Context

> AI-optimized architectural reference for **Vesper `v0.4.14`** (`com.vesper.audio`), generated strictly from source code on branch `main`. All paths and symbols refer to the live repository layout at `d:\Vesper`.

---

## 1. Project Overview & Tech Stack

**Vesper** is a Windows-only, **100% local, offline-first audiophile Hi-Res desktop music player** built on **Tauri v2**. All audio decoding, DSP processing, resampling, FFT analysis, and hardware output execute natively in Rust—there is zero HTML5 Audio or Web Audio API playback.

**Core Design Guarantees:**
- Bit-perfect bypass path (WASAPI Exclusive Event-Driven & ASIO Beta) preserving native integer PCM or DoP/Native DSD samples when DSP is idle or hard-bypassed.
- Real-time thread isolation via lock-free SPSC ring buffer (`ringbuf`) between the decoder/DSP orchestrator thread and the OS audio render thread (zero heap allocations and zero blocking mutexes inside audio render callbacks).
- Strictly offline by default; only two opt-in HTTPS actions exist (manual LRCLIB `.lrc` fetch and user-triggered GitHub Releases update check/download).

### Exact Tech Stack & Manifest Versions

Pulled verbatim from `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `tsconfig.json`, and `vite.config.ts`:

| Layer | Component / Crate / Package | Version & Config | Purpose |
| :--- | :--- | :--- | :--- |
| **Desktop Shell** | `tauri` / `@tauri-apps/api` / `@tauri-apps/cli` | `2.13` (`tray-icon`, `image-png`, `protocol-asset`) / `^2.13.0` / `^2.13.1` | Native Windows WebView2 shell, IPC, tray, asset protocol |
| **Build Tooling** | `tauri-build` / `vite` / `typescript` | `2.8` / `^7.0.0` (port `1420`, `strictPort`) / `^5.8.3` | Compilation, bundling (`tsc --noEmit && vite build`) |
| **Tauri Plugins** | `tauri-plugin-dialog`, `opener`, `window-state`, `global-shortcut`, `single-instance` | `2.9`, `2.7`, `2.5`, `2.4`, `2.5` (Rust) | Native file dialogs, external opener, window persistence, shortcuts, single-instance Open With |
| **Rust Toolchain** | `vesper_lib` (`src-tauri/Cargo.toml`) | Edition `2024`, MSRV `rust-version = "1.89"`, `crate-type = ["rlib"]` | MinGW `x86_64-pc-windows-gnu` compatible; `dev.opt-level = 1`, `dev.package."*".opt-level = 3` |
| **Audio Decoding** | `symphonia` (`all`, `opt-simd`), `symphonia-core`, `symphonia-opus`, `wavicle` | `0.6`, `0.6`, `0.1`, `0.2` | FLAC/WAV/ALAC/AIFF/MP3/AAC/Vorbis/Opus + WavPack PCM; custom pure-Rust DSD, WV DSD & SACD ISO |
| **DSP & Analysis** | `rubato`, `audioadapter-buffers`, `rustfft`, `ebur128` (`precision-true-peak`), `hound` | `5.1`, `5.1`, `6.4`, `0.1.11`, `3.5` | FFT sinc resampling, polyphase min-phase FIR, overlap-save convolution, FFT/spectrogram, R128/dBTP, IR WAV |
| **Output & OS** | `wasapi`, `windows` | `0.28`, `0.62` | WASAPI Exclusive/Shared, MMCSS `Pro Audio`, `IAudioEndpointVolume`, raw COM `IASIO`, WinRT SMTC, Registry |
| **Concurrency** | `ringbuf`, `crossbeam-channel`, `parking_lot`, `tokio` | `0.6`, `0.5`, `0.13`, `1` (`rt-multi-thread`, `sync`, `time`, `macros`) | Lock-free SPSC ring buffers, command/event channels, fast mutexes, blocking task offload |
| **Library & Storage** | `rusqlite` (`bundled`), `lofty`, `notify`, `walkdir` | `0.44`, `0.26`, `9.0`, `2` | SQLite index/migrations, tag & cover read/write, FS watcher, recursive folder scanning |
| **Opt-in Network** | `ureq` (`default-features = false`, `native-tls`, `gzip`, `json`), `sha2` | `3.6`, `0.11` | Windows Schannel HTTPS for LRCLIB & GitHub updater + SHA-256 verification |
| **Serialization / Errors** | `serde` (`derive`), `serde_json`, `thiserror` | `1`, `1`, `2` | IPC/config serialization and typed `AudioError`/`LibraryError` |
| **Frontend Core** | `react`, `react-dom`, `zustand`, `@tanstack/react-virtual` | `^19.1.10`, `^19.1.10`, `^5.1.0`, `^3.15.4` | UI runtime, isolated state stores, 60fps virtualized lists |
| **Styling & UI (5-repo set)** | `tailwindcss` (`@tailwindcss/vite`), Radix (`shadcn/ui`), `lucide-react`, `cmdk`, `sonner`, `vaul` | `^4.3.5`, Radix `1.x–2.x`, `^1.94.0`, `^1.1.1`, `^2.0.8`, `^1.1.2` | Obsidian dark UI, `strokeWidth={1.5}` icons, Command Palette, toasts, drawers |
| **CSS Utilities** | `class-variance-authority`, `clsx`, `tailwind-merge` | `^0.7.1`, `^2.1.1`, `^3.7.3` | Component variant styling (`src/lib/utils.ts -> cn()`) |

---

## 2. Directory Structure & File Map

*(Excludes generated/noise directories: `.git/`, `node_modules/`, `dist/`, `target/`, `release-staging/`, `WixTools/`, lockfiles.)*

```text
d:\Vesper\
├── .github/workflows/ci.yml              # Windows CI: npm build, clippy, cargo test, release ignored resampler suite
├── components.json                       # shadcn/ui (new-york, zinc base, CSS vars, @/ aliases)
├── index.html                            # SPA HTML shell mounting #root
├── package.json                          # Frontend deps & scripts (v0.4.14)
├── tsconfig.json                         # TS strict config (noUnusedLocals, noUnusedParameters, @/* -> ./src/*)
├── vite.config.ts                        # Vite 7 + React + Tailwind v4, port 1420, optional TAURI_DEV_HOST
├── docs/
│   ├── IMPLEMENTATION_PLAN.md            # Historical v0.1 architecture plan
│   ├── UPGRADE_PLAN_V2.md                # Historical v0.2–v0.4 upgrade plan
│   ├── SECURITY_CSP.md                   # CSP rationale & local font bundling notes
│   └── screenshots/                      # 19 frontend gallery PNGs (referenced by README.md)
├── assets/vesper-logo-square.png         # Source square branding asset
├── logo/vesper-logo.png                  # Source logo image
├── src/                                  # React 19 + TypeScript frontend
│   ├── main.tsx                          # Entry point (`?view=island` -> TaskbarIslandView; else ErrorBoundary + App)
│   ├── App.tsx                           # Root shell, Tauri event listeners, drag-drop, About/Updater modal
│   ├── vite-env.d.ts                     # Vite type declarations
│   ├── styles/globals.css                # Local @font-face (Inter/JetBrains Mono), obsidian tokens, .tabular-mono
│   ├── assets/
│   │   ├── fonts/*.woff2                 # 6 bundled variable font files (vietnamese/latin-ext/latin)
│   │   ├── vesper-logo.png               # Sidebar/EmptyState logo
│   │   └── vesper-mark.svg               # Monochrome vector mark
│   ├── stores/
│   │   ├── useAudioConfigStore.ts        # AudioConfig, devices, signalPath, clipTelemetry
│   │   ├── useLibraryStore.ts            # Folders, albums, artists, tracks, favorites, playlists, scan/DR progress
│   │   ├── usePlayerStore.ts             # PlaybackState, currentTrack, queue/queueEntries, shuffle, repeat, autoDj
│   │   ├── useProgressStore.ts           # Isolated 10 Hz positionMs/durationMs store (Seekbar & Lyrics only)
│   │   └── useUiStore.ts                 # NavView, drill-downs, activeDrawer, NowPlaying/Fullscreen, TagEditor target
│   ├── lib/
│   │   ├── albumColor.ts                 # Inverse-album dominant color extractor & Taskbar Island palette builder
│   │   ├── tauri.ts                      # Typed IPC wrapper (`api`) + `coverUrl()` via `convertFileSrc`
│   │   ├── types.ts                      # TS mirrors of Rust IPC structs/enums
│   │   ├── fftHub.ts                     # Ref-counted FFT Channel hub w/ 200ms unsubscribe debounce & generation guard
│   │   ├── scrollMemory.ts               # In-memory scroll offset map per view for back-navigation restoration
│   │   ├── shortcuts.ts                  # Global keyboard shortcuts (`useGlobalShortcuts`)
│   │   ├── updater.ts                    # Frontend helper wrapping update check/install commands
│   │   ├── format.ts                     # Duration, sample rate, format badge, hi-res helpers
│   │   ├── useScrollRailVisibility.ts    # Auto-hide timer hook for AlphabetRail
│   │   └── utils.ts                      # `cn()` Tailwind class merge helper
│   └── components/
│       ├── command/CommandPalette.tsx    # cmdk Ctrl+K palette (search, DAC, output mode, upsampling, EQ)
│       ├── drawers/
│       │   ├── AudioOutputDrawer.tsx     # vaul drawer: Output/ASIO(Beta)/Volume/Memory Play, Upscaling/DSD, Tray & Island
│       │   ├── EqDrawer.tsx              # vaul drawer: Hard bypass, Headroom, ReplayGain, 10-band EQ, IR Conv, BS2B
│       │   ├── LyricsQueueDrawer.tsx     # vaul drawer: Synced Lyrics, split Up Next/Auto-DJ Queue, Auto-DJ tab
│       │   ├── SignalPathSpectrogramDrawer.tsx # Signal path node graph + offline spectrogram inspector
│       │   └── TagEditorDrawer.tsx       # Metadata & embedded front cover editor (`lofty` backend)
│       ├── island/
│       │   └── TaskbarIslandView.tsx     # Win11 Taskbar Dynamic Island overlay (Compact + Hover Expand, lyrics, FFT)
│       ├── layout/
│       │   ├── EmptyState.tsx            # First-run screen before watched folders exist
│       │   ├── MainView.tsx              # Primary router between library views & Album/Artist/Folder drill-downs
│       │   ├── NowPlayingView.tsx        # Dedicated immersive & fullscreen player + `WideSpectrumCanvas`
│       │   ├── PlayerBar.tsx             # Floating bottom bar: track info, badge, seekbar, transport, volume, mini FFT
│       │   └── Sidebar.tsx               # Navigation rail, branding mark, watched folders, scan/DR indicators
│       ├── library/
│       │   ├── AlbumGrid.tsx             # Virtualized album grid w/ AlphabetRail & scroll memory
│       │   ├── AlphabetRail.tsx          # Vietnamese-diacritic-aware `#/A–Z` scrub rail & floating HUD
│       │   ├── LibraryViews.tsx          # Artists, Folders, Playlists, Smart Playlists, Focus Filters, History & Stats
│       │   └── TrackListVirtual.tsx      # Virtualized track table w/ ContextMenu (play next, favorite, playlist, tag, DR)
│       ├── visualizer/
│       │   ├── MiniSpectrumCanvas.tsx    # PlayerBar compact live FFT bar canvas
│       │   └── SpectrogramCanvas.tsx     # Offline full-track spectrogram renderer & cutoff classifier
│       └── ui/                           # 10 shadcn/ui primitives (badge, button, context-menu, scroll-area, select, separator, slider, switch, tabs, tooltip)
└── src-tauri/
    ├── build.rs                          # `tauri_build::build()`
    ├── Cargo.toml                        # Rust manifest (v0.4.14, edition 2024, MSRV 1.89)
    ├── tauri.conf.json                   # Window config, CSP, assetProtocol scope, 15 file associations, icons
    ├── capabilities/
    │   ├── default.json                  # Tauri v2 ACL capabilities (`main`)
    │   └── taskbar-island.json           # Least-privilege capability strictly for `taskbar-island`
    ├── icons/                            # Generated icons + `tray-mono.png`
    ├── src/
    │   ├── main.rs                       # Windows GUI entry (`vesper_lib::run()`)
    │   ├── lib.rs                        # App setup, 92 IPC registrations, close-to-tray, tray, event/progress/FFT bridges
    │   ├── config.rs                     # `PersistedConfig` atomic JSON load/save (audio, watchedFolders, autoDj, taskbarIsland)
    │   ├── state.rs                      # `AppState`, `PlayQueue`/`QueueEntry`, Auto-DJ, per-window `fft_channels`, Island state
    │   ├── audio/
    │   │   ├── mod.rs                    # Public audio module exports
    │   │   ├── types.rs                  # `AudioError`, `AudioConfig`, `DspConfig`, `TrackRequest`, `AudioEngineEvent`
    │   │   ├── signal_path.rs            # `SignalPath::build_with_memory()`, `SignalQuality`, `SignalNode`
    │   │   ├── memory_play.rs            # `CompactSamples` (`i16`/`i32`/`u8`), `MemoryTrackDecoder`, `try_preload_track`
    │   │   ├── engine/
    │   │   │   ├── mod.rs                # `AudioEngine` API, `EngineCommand`, `SharedTelemetry`, `ActiveSession`
    │   │   │   ├── orchestrator.rs       # `run_decoder_orchestrator`, gapless handoff, `push_all_blocking` backoff
    │   │   │   └── session.rs            # `open_session`: decoder, Memory Play, ASIO/WASAPI negotiation, pre-fill
    │   │   ├── decoder/
    │   │   │   ├── mod.rs                # `AudioSourceDecoder` trait, `open_decoder_with_config`
    │   │   │   ├── symphonia_dec.rs      # `SymphoniaDecoder` (8 MB probe, sniff fallback, dOps BE→LE, ResetRequired, fallback meta)
    │   │   │   ├── wavpack_dec.rs        # `WavPackDecoder` (`wavicle` PCM + mode-0 WV DSD)
    │   │   │   ├── cue.rs                # CUE sheet parser (`parse_cue_file`, `parse_cue_str`)
    │   │   │   ├── dsd/
    │   │   │   │   ├── mod.rs            # `DsdDecoder` (`.dsf` LSB-first / `.dff` MSB-first)
    │   │   │   │   └── decimator.rs      # `MultiStageDsdDecimator` (Byte-LUT + half-band + 127-tap Kaiser)
    │   │   │   └── sacd/
    │   │   │       ├── mod.rs            # `parse_sacd_iso_tracks`, `SacdIsoDecoder` (2048/2064 sectors)
    │   │   │       ├── dst.rs            # `decode_sacd_frame` (uncompressed only; DST returns `UnsupportedDst`)
    │   │   │       └── downmix.rs        # ITU-R BS.775 multichannel → stereo `downmix_frame_to_stereo`
    │   │   ├── dsp/
    │   │   │   ├── mod.rs                # `DspPipeline`, `DspLiveHandles`
    │   │   │   ├── bypass.rs             # `should_bypass_dsp()` hard bit-perfect check
    │   │   │   ├── resampler.rs          # `VesperResampler`: `LinearFftBackend` + `PolyphaseMinPhaseBackend`
    │   │   │   ├── eq.rs                 # `ParametricEq` (10-band f64 biquad) + AutoEQ import/export
    │   │   │   ├── convolution.rs        # `PartitionedConvolver` (overlap-save FFT f64, mono/stereo/4ch IR)
    │   │   │   ├── crossfeed.rs          # `Bs2bCrossfeed` (see Tech Debt §8.2)
    │   │   │   ├── dither.rs             # `TpdfDither`
    │   │   │   ├── replaygain.rs         # `compute_replaygain_linear()` w/ peak safety
    │   │   │   └── dsd_modulator.rs      # `SigmaDeltaModulator` (Order 5/7 CRFB PCM → DSD64/128/256)
    │   │   ├── output/
    │   │   │   ├── mod.rs                # `AudioDeviceInfo`, `AudioDeviceBackend`, `NegotiatedFormat`, `StreamExitReason`
    │   │   │   ├── wasapi_out.rs         # WASAPI Exclusive/Shared, 768 kHz probe, `MmcssGuard`, `RtControl`
    │   │   │   ├── asio_out.rs           # Pure-Rust COM `IAsioVtbl` (Beta), native DSD, `catch_unwind` callbacks
    │   │   │   ├── device_monitor.rs     # `DeviceMonitor` COM MTA hot-unplug watcher
    │   │   │   └── endpoint_volume.rs    # Windows `IAudioEndpointVolume` helper
    │   │   └── analysis/
    │   │       ├── mod.rs                # Public analysis exports
    │   │       └── fft.rs                # `RealtimeFftAnalyzer` (64-band log FFT) & `compute_offline_spectrogram`
    │   ├── commands/                     # Thin Tauri IPC handlers (5 files, 92 commands total)
    │   │   ├── mod.rs
    │   │   ├── playback.rs               # 17 playback, queue & local Auto-DJ commands
    │   │   ├── audio_settings.rs         # 22 device/mode/volume/memory/clip/external/island commands
    │   │   ├── dsp.rs                    # 12 bypass/EQ/headroom/RG/DSD/conv/crossfeed commands
    │   │   ├── library.rs                # 38 library/playlist/lyrics/DR/tags/smart/m3u/stats/update commands
    │   │   └── analysis.rs               # 3 FFT Channel & spectrogram commands
    │   ├── library/
    │   │   ├── mod.rs                    # Library DTOs (`TrackRecord`, `AlbumSummary`, `FocusFilter`, etc.)
    │   │   ├── auto_dj.rs                # 100% local Auto-DJ engine (`SplitMix64`, 4-tier anti-repeat, similarity, unit Album)
    │   │   ├── db.rs                     # `LibraryDb` (SQLite v3, Union-Find albums, migrations, smart playlists)
    │   │   ├── scanner.rs                # `scan_folders`, `inspect_audio_file`, `canonical_album_key`, cover caching
    │   │   ├── watcher.rs                # `LibraryWatcher` (`notify 9.0`, 1.2s debounce)
    │   │   ├── lyrics.rs                 # `load_lyrics_for_track`, `parse_lrc` (standard + Enhanced `<mm:ss.xx>`)
    │   │   ├── lyrics_fetcher.rs         # Opt-in LRCLIB `.lrc` downloader & local sidecar saver
    │   │   ├── m3u.rs                    # UTF-8 `.m3u8` import/export
    │   │   ├── tag_editor.rs             # `write_track_tags` (`lofty` round-trip, virtual track read-only guard)
    │   │   └── analysis_worker.rs        # Background EBU R128 + TT DR scanner worker
    │   └── platform/
    │       ├── mod.rs
    │       ├── smtc.rs                   # WinRT `SmtcController` (media keys & Windows 11 media flyout)
    │       ├── taskbar_island.rs         # Win32 `taskbar-island` overlay (TranslucentTB-safe, Z-order, fullscreen hide, drag)
    │       ├── open_paths.rs             # File Association / Single-Instance / drag-drop path routing
    │       └── updater.rs                # `build_https_agent`, GitHub Release semver check, SHA-256 download
    └── tests/                            # 8 integration test suites
        ├── audio_core_tests.rs
        ├── library_tests.rs
        ├── milestone1_tests.rs
        ├── milestone2_tests.rs
        ├── milestone3_tests.rs
        ├── multiformat_tests.rs          # Multi-format deterministic + real `ffmpeg` end-to-end suite
        ├── phase4_stress_tests.rs
        └── resampler_precision_tests.rs  # #[ignore] heavy release precision/throughput suite
```

---

## 3. System Architecture & Data Flow

Vesper follows an **event-driven Tauri v2 desktop architecture** with strict real-time audio isolation in Rust and isolated, low-churn Zustand state stores in React.

### Audio Engine Threading & Data Pipeline

```text
React UI / Shortcuts / SMTC / Tray
        │  invoke(...)
        ▼
Tauri Commands (src-tauri/src/commands/*)
        │  AudioEngine::send_cmd (crossbeam bounded/unbounded)
        ▼
[vesper-audio-orch]  (audio/engine/orchestrator.rs -> run_decoder_orchestrator)
  ├── session.rs -> open_session()
  ├── Decoder (Symphonia / DSD / WavPack / SACD ISO) OR MemoryTrackDecoder (CompactSamples)
  ├── DspPipeline (audio/dsp/mod.rs)
  │     ├── bypass == true  ──► Bit-exact integer / DoP / Native DSD wire packing
  │     └── bypass == false ──► Headroom → ReplayGain → 10-band EQ → IR Conv → BS2B
  │                             → Resampler → (opt) Sigma-Delta → 64-bit Vol → Clip Meter → TPDF Dither
  ├── FFT Tap (drop-oldest HeapRb<f32>, 16_384 samples) ──► [vesper-fft-stream] (~45 fps, 22 ms)
  │                                                               │ Channel<Vec<u8>>
  │                                                               ▼
  │                                                         src/lib/fftHub.ts ──► Canvas (Mini / Wide)
  └── Audio SPSC RingBuf (HeapRb<u8>, min 600 ms, 150 ms pre-fill before stream open)
        │  lock-free Consumer::pop_slice (zero alloc, zero mutex)
        ▼
[vesper-wasapi-rt] (MMCSS "Pro Audio")  OR  [vesper-asio-rt] (STA COM + 5 ms message pump)
        │
        ▼
   DAC / Hardware Endpoint
```

### All Background Threads

| Thread Name | Spawned In | Responsibility |
| :--- | :--- | :--- |
| `vesper-audio-orch` | `audio/engine/mod.rs` | Processes `EngineCommand`, drives decoder/DSP, feeds ringbuf w/ bounded backoff (`1→2→4 ms`), handles gapless preload & hot-reconfigure |
| `vesper-wasapi-rt` | `audio/engine/session.rs` | Event-driven WASAPI render loop under `MmcssGuard::enter_pro_audio()`; monitors `AUDCLNT_E_DEVICE_INVALIDATED` |
| `vesper-asio-rt` | `audio/engine/session.rs` | STA COM `IASIO` stream lifecycle with `PeekMessageW`/`DispatchMessageW` pump every 5 ms |
| `vesper-device-mon` | `audio/output/device_monitor.rs` | COM MTA watcher emitting `DeviceNotification` on USB DAC connect/disconnect |
| `vesper-event-bridge` | `src-tauri/src/lib.rs` | Maps `AudioEngineEvent` → Tauri events, updates `SmtcController`, advances queue & records `play_history` on `TrackFinished` |
| `vesper-progress-tick` | `src-tauri/src/lib.rs` | Emits `player://progress` every `100 ms` and `audio://clip-telemetry` every `300 ms` (only when changed while playing) |
| `vesper-fft-stream` | `src-tauri/src/lib.rs` | Drains FFT ringbuf every `22 ms` (~45 fps) while playing and fans out `Vec<u8>` to all subscribed window slots in `fft_channels` (`main` / `taskbar-island`) |
| `vesper-island-watcher` | `platform/taskbar_island.rs` | Parks completely while hidden; wakes every `250 ms` when visible to enforce `HWND_TOPMOST` above `Shell_TrayWnd` and auto-hide on fullscreen or auto-hidden taskbar |
| `vesper-fs-watcher` | `library/watcher.rs` | `notify 9.0` recursive folder watch debounced at `1200 ms` (`300 ms` poll timeout) |
| `vesper-scanner` | `commands/library.rs` | Background incremental scan emitting `library://scan-progress` (throttled every 20 files) & `library://updated` |
| `vesper-r128-dr` | `library/analysis_worker.rs` | Cancellable EBU R128 + TT DR scanner updating SQLite & emitting `library://analysis-progress` |

### Frontend State Management & Caching

- **5 Zustand Stores (`src/stores/`):**
  - `useProgressStore`: Isolated high-frequency (~10 Hz) `positionMs`/`durationMs`. Only Seekbar and Lyrics subscribe so virtualized lists never re-render.
  - `usePlayerStore`: `PlaybackState`, `currentTrack`, `queue`, `queueEntries`, `currentIndex`, `shuffle`, `repeat`, `autoDjEnabled`, `autoDjConfig` (synced via `player://queue-updated`).
  - `useAudioConfigStore`: `AudioConfig`, `AudioDeviceInfo[]`, `SignalPath`, `ClipTelemetry`.
  - `useLibraryStore`: `watchedFolders`, `albums`, `artists`, `tracks`, `favorites`, `folderTree`, `playlists`, `smartPlaylists`, `scanProgress`, `analysisProgress`.
  - `useUiStore`: `NavView`, active drill-down (album/artist/folder/playlist), `activeDrawer` (`"output" | "signal" | "eq" | "lyrics-queue" | null`), Now Playing & Fullscreen flags, `tagEditorTrack`.
- **View Scroll Memory (`src/lib/scrollMemory.ts`):** In-memory map preserving vertical scroll offsets across Album/Artist drill-down and back navigation.
- **FFT Pub/Sub Hub (`src/lib/fftHub.ts`):** Single shared backend FFT `Channel<Vec<u8>>` with ref-counted listeners, `200 ms` debounced unsubscribe (avoids teardown race when switching `PlayerBar` ↔ `NowPlayingView`), and monotonic `generation` matched by backend `VersionedSlot`.
- **Cover Art Cache:** Content-addressed FNV-1a 64-bit hashes stored under `<app_cache_dir>/covers/<hash>.<ext>`. Startup runs `LibraryDb::migrate_external_covers_to_cache(&covers_dir)` so all artwork complies with `assetProtocol.scope`.
- **Memory Play Cache (`audio/memory_play.rs`):** Pre-decodes active track (and gapless next track when enabled) into a single compact immutable buffer (`CompactSamples`: `Arc<[i16]>` 2 B/sample, `Arc<[i32]>` 4 B/sample, or `Arc<[u8]>` 1 B/sample) when estimated size ≤ configured budget (`512` / `1024` / `2048 MB`). Falls back to streaming buffer with a `Notice` toast if over budget.

### Security, CSP & Opt-in External Integrations

- **CSP (`src-tauri/tauri.conf.json`):** `default-src 'self'; img-src 'self' asset: http://asset.localhost data: blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost`.
- **Asset Protocol:** Enabled and scoped strictly to `["$APPCACHE/covers/**"]`.
- **Fonts:** 6 variable `.woff2` files (`Inter` & `JetBrains Mono`) bundled under `src/assets/fonts/`; zero Google Fonts network access.
- **Opt-in Network (strictly user-initiated, via `platform/updater.rs -> build_https_agent()` using `ureq::tls::TlsProvider::NativeTls` + `RootCerts::PlatformVerifier`):**
  1. `library/lyrics_fetcher.rs -> fetch_lyrics_lrclib()`: GET `https://lrclib.net/api/get` → optional local `.lrc` sidecar save next to audio file.
  2. `platform/updater.rs -> check_github_update()` / `download_and_verify_installer()`: GET `https://api.github.com/repos/huynguyen020705/vesper/releases/latest`, verifies download URL prefix (`https://github.com/huynguyen020705/vesper/releases/download/`), max size (`128 MB` installer, `1 MB` checksums), SHA-256 against `SHA256SUMS.txt`, spawns NSIS installer and calls `app.exit(0)` after `400 ms`.

---

## 4. Core Modules & Key Abstractions

### 4.1 Audio Engine & Session Orchestration
- `src-tauri/src/audio/engine/mod.rs`: `AudioEngine` (public facade: `play_track`, `preload_next`, `pause`, `resume`, `stop`, `seek`, `update_config`, `set_exclusive_volume_live`, `clip_telemetry`, `reset_clip_counter`, `list_devices`, `open_asio_panel`, `get_signal_path`, `subscribe_events`, `take_fft_consumer`), `SharedTelemetry` (lock-free `state_atomic`, `playback_generation`/`active_generation` race guards, `RtControl`, `DspLiveHandles`).
- `src-tauri/src/audio/engine/session.rs`: `open_session()` — opens decoder, applies Memory Play preload, selects ASIO (w/ fallback to WASAPI Shared if no driver detected) or WASAPI (probing exclusive rates only when upsampling is active), constructs `DspPipeline`, builds `SignalPath`, allocates `HeapRb<u8>` (min `600 ms`), pre-fills `150 ms` before spawning RT render thread.
- `src-tauri/src/audio/engine/orchestrator.rs`: `run_decoder_orchestrator()` — drains `DeviceNotification`, processes `EngineCommand`, feeds DSP → ringbuf with bounded `1→2→4 ms` backoff (`push_all_blocking`), handles gapless same-rate handoff vs rate-change reopen, updates clip telemetry, respects stale `playback_generation`.
- `src-tauri/src/audio/memory_play.rs`: `CompactSamples`, `MemoryTrackDecoder`, `MemoryPreloadResult`, `try_preload_track()`, `estimate_decoded_bytes()`, `bytes_per_sample()`. Converts to normalized `f64` per `1024`-frame chunk (`MEMORY_CHUNK_FRAMES`) inside `decode_next` while keeping bit-exact integer/DSD samples.
- `src-tauri/src/audio/signal_path.rs`: `SignalPath::build_with_memory()`, `SignalQuality` (`BitPerfect`, `Enhanced`, `Shared`), `NodeStatus`, `SignalNode`. Transparently annotates `classification_detail` (`"DAC Hardware Vol"` or `"64-bit Volume"`) and `ram_cached`.

### 4.2 Decoders (`AudioSourceDecoder` trait in `src-tauri/src/audio/decoder/mod.rs`)
- Factory: `open_decoder()`, `open_decoder_with_config(req, dsd_mode, dsd_pcm)`.
- `symphonia_dec.rs -> SymphoniaDecoder`: Uses cached `OnceLock` `Probe` (8 MiB depth) & `CodecRegistry` (default codecs + `symphonia_opus::OpusDecoder`) with empty-hint magic-byte retry for misnamed containers, `normalize_opus_extra_data()` BE→LE fixup for ISO/MP4 `dOps` v0 (`symphonia-format-isomp4 0.6.1`), exact `well_known` `AudioCodecId`/`FormatId` mapping in `detect_codec()`, `media_info()` duration fallback for MKV/WebM, `TimeBase`-aware seeking, `ResetRequired` decoder rebuilds, consecutive decode-error cap (32), and `probe_symphonia_metadata()` fallback for containers `lofty` cannot read. Enforces CUE `[start_frame, end_frame)` window. Right-shifts MSB-aligned `i32` by `32 - bit_depth` to recover exact original integer sample values for Bit-Perfect bypass.
- `dsd/mod.rs -> DsdDecoder`: Pure-Rust `.dsf` (LSB-first planar blocks, reversed to MSB-first) and `.dff` (DSDIFF MSB-first interleaved). Supports `DsdMode::{DoP, NativeDsd, Pcm}`.
- `dsd/decimator.rs -> MultiStageDsdDecimator`: 3-stage cascaded `f64` decimator — Stage 1: 8× Byte-LUT polyphase FIR (64-tap Kaiser β=10.5); Stage 2: cascaded 31-tap Blackman-Harris half-band 2× decimators; Stage 3: 127-tap Kaiser final LPF (`24 / 30 / 50 kHz`) + `+0 / +6 dB` SACD gain.
- `wavpack_dec.rs -> WavPackDecoder`: Lossless PCM via `wavicle::decode_stream` + pure-Rust `wvpk` / `ID_DSD_BLOCK` parser supporting **mode 0 (uncompressed)** WavPack 5 DSD.
- `sacd/mod.rs -> parse_sacd_iso_tracks()`, `SacdIsoDecoder`: Supports 2048-byte ISO and 2064-byte raw sectors, `SACDMTOC` at LSN 510, Stereo & Multichannel Area TOCs.
  - `sacd/dst.rs -> decode_sacd_frame()`: Validates 1-byte uncompressed DST header (`DSTCoded == 0`, 6 zero stuffing bits per ISO/IEC 14496-3 Subpart 10). Returns `AudioError::UnsupportedDst` for compressed frames.
  - `sacd/downmix.rs -> downmix_frame_to_stereo()`: Peak-safe ITU-R BS.775 downmix matrix (1–6 ch, LFE omitted).
- `cue.rs -> parse_cue_file()`, `parse_cue_str()`: Parses `.cue` virtual tracks into frame ranges.

### 4.3 DSP Pipeline (`src-tauri/src/audio/dsp/mod.rs -> DspPipeline`, `DspLiveHandles`)
- `bypass.rs -> should_bypass_dsp()`: Forces bypass for DoP/Native DSD; otherwise bypasses only when output ≠ Shared, `source_channels == wire_channels`, source rate == target rate, software volume not attenuating, and either `hard_bypass == true` or every DSP stage is idle.
- Execution order when active: `remix_channels_f64()` (mono→stereo, stereo→5.1/7.1, 3–8ch→stereo BS.775 downmix) → `headroom_db` (`-6..=0 dB` ISP guard; smart-defaults to `-3 dB` when enabling EQ/upsampling/convolution from `0 dB`) → `replaygain.rs -> compute_replaygain_linear()` (peak-safe) → `eq.rs -> ParametricEq` (10-band `f64` biquad + `parse_autoeq_txt`/`export_autoeq_txt`) → `convolution.rs -> PartitionedConvolver` (overlap-save FFT `f64`, mono/stereo/true-stereo 4ch, auto-resamples IR) → `crossfeed.rs -> Bs2bCrossfeed` (Off/Default/ChuMoy/JanMeier/Custom; **see §8.2**) → `resampler.rs -> VesperResampler` → `dsd_modulator.rs -> SigmaDeltaModulator` (Order 5/7 CRFB loop targeting DSD64/128/256) → de-zippered 64-bit float volume + peak/clip telemetry → `dither.rs -> TpdfDither` + integer/float wire packing.
- `resampler.rs -> VesperResampler`:
  - `resolve_target_sample_rate(source_rate, mode, dac_rates)` clamps to DAC capabilities and returns optional warning toast text.
  - `LinearFftBackend`: `rubato::Fft<f64>` (`BlackmanHarris2` Steep / `Hann2` Gentle, `RESAMPLER_CHUNK_FRAMES = 1024`), explicit `output_delay()` trimming, exact-length zero-padded `flush()`.
  - `PolyphaseMinPhaseBackend`: `POLY_PHASES = 128` reversed-tap branches, 4-point Lagrange cubic interpolation (single-branch fast path for exact integer ratios), Kaiser window (`β = 13.5`, `144` base taps Steep / `β = 9.0`, `96` base taps Gentle), real-cepstrum Hilbert phase reconstruction (`fft_len = max(4096, (proto_len * 8).next_power_of_two())`, floor `1e-9`).

### 4.4 Windows Output Backends & Analysis
- `audio/output/wasapi_out.rs`: `STANDARD_PROBE_RATES` (`44.1 kHz` through `705_600` & `768_000 Hz`), `list_output_devices()`, `probe_device_exclusive_rates()`, `negotiate_format()` (tries Exclusive int32/24 → int24 → int16 → float32; falls back to Shared if busy/unsupported), `run_wasapi_render_loop()`, `MmcssGuard`, `RtControl` (atomics: `stop`, `reconfigure`, `paused`, `drain_before_exit`, `shared_volume_bits`, `played_frames`, `underrun_count`, `underrun_frames`), `apply_shared_volume_in_place()` (handles float32 + int16/24/32), `classify_wasapi_error()` (prefers direct `HRESULT` matching).
- `audio/output/asio_out.rs`: Pure-Rust Windows x64 COM `IAsioVtbl` (no `asio-sys`/`bindgen`/Steinberg SDK). `list_asio_devices()`, `open_asio_control_panel()`, `run_asio_render_loop()`, `write_asio_channels()` (Int16/24/32 LSB, Float32/64, DSD `0x69` silence vs `0x00` PCM silence). All `extern "C"` callbacks wrapped in `catch_unwind(AssertUnwindSafe(...))`. Handles `kAsioResetRequest`/`kAsioResyncRequest`/`kAsioLatenciesChanged` & `sample_rate_did_change` via atomic flags; waits up to `200 ms` on `callback_in_flight` before releasing context.
- `audio/output/endpoint_volume.rs`: `probe_hardware_volume_support()`, `get_endpoint_volume()`, `set_endpoint_volume()` via Core Audio `IAudioEndpointVolume`.
- `audio/output/device_monitor.rs`: `DeviceMonitor` wrapping `wasapi::DeviceEventCallbacks`.
- `audio/analysis/fft.rs`: `RealtimeFftAnalyzer` (2048-pt Hann FFT → `FFT_BANDS = 64` log-spaced `u8` bins) and `compute_offline_spectrogram(path, 256, 128)` → `SpectrogramData` including cutoff frequency heuristic.

### 4.5 Library, Metadata & Platform
- `library/db.rs -> LibraryDb`: SQLite WAL database (`PRAGMA user_version = 3`).
  - `get_albums()` uses an internal `DisjointSet` (Union-Find) consolidating multi-artist albums (e.g., `Wren Evans` + `Wren Evans; itsnk` on album `NỔ`); `non_root_parent_dir()` steps above `CD 1`/`Disc 02` subfolders so multi-disc folders share one album key.
  - `get_album_tracks()` performs Rust Unicode `.trim().to_lowercase()` matching (**see §8.6**) and sorts by `(disc_number>0 else 1, track_number else u32::MAX, title)`.
  - Supports Focus Filters (`query_tracks_focus`), Smart Playlists (JSON rules), Play History (`record_play_history`, `get_listening_stats`), Multi-version Editions (`get_album_editions`).
- `library/scanner.rs`: `scan_folders()`, `inspect_audio_file()`, `is_indexable_audio_path()`, `parse_disc_folder_name()`, `infer_disc_number_from_path()`, `canonical_album_key()`, `compute_edition_label()`, `find_folder_cover()`, `cache_cover_file()`. Normalizes `disc_number == 0` to `None` and infers missing disc numbers from `CD`/`Disc`/`Disk` parent folders. Uses content-sniffed `lofty::probe::Probe::guess_file_type()`, forces Opus `48 kHz` playback rate, excludes `.mp4` (animated album covers), guards video-only `.webm` files, and falls back to `open_decoder()` + `probe_symphonia_metadata()` for `.webm`/`.mka`/`.m4a`/`.m4b`/`.ogg`/`.oga`/`.opus`/`.aac`/`.alac`/`.caf` or missing duration/sample rate. Detects sibling `.pdf` booklets and `.cue` / SACD `.iso` virtual tracks.
- `library/analysis_worker.rs`: `compute_loudness_and_dr_pcm()`, `analyze_track_loudness_and_dr()` (EBU R128 integrated LUFS, `-18 - LUFS` ReplayGain 2.0, precision True Peak dBTP, TT DR 3-second top-20% RMS vs 2nd-highest peak), `spawn_analysis_worker()`.
- `library/lyrics.rs`: `load_lyrics_for_track()` (checks sibling `<stem>.lrc`, falls back to embedded `ItemKey::Lyrics`), `parse_lrc()` (supports `[offset:+/-ms]`, multi-timestamps, Enhanced LRC `<mm:ss.xx>word`).
- `library/tag_editor.rs`: `write_track_tags()` writes metadata + front cover via content-sniffed `lofty 0.26` and caches new cover in `covers_dir`. Refuses virtual `.cue` / `.iso` tracks.
- `library/m3u.rs`: `import_m3u8()` / `export_m3u8()` (UTF-8, preserves Vietnamese filenames).
- `platform/smtc.rs -> SmtcController`: WinRT `SystemMediaTransportControls` interop (`ISystemMediaTransportControlsInterop`) binding metadata/thumbnail/timeline and media keys (`Play`, `Pause`, `Stop`, `Next`, `Previous`).
- `platform/open_paths.rs`: `SUPPORTED_OPEN_EXTENSIONS`, `is_supported_audio_path()`, `partition_external_paths()`, `handle_external_paths()`.

### 4.6 Frontend Highlights
- `src/main.tsx`: Wraps `<App />` in a React `ErrorBoundary` rendering a recoverable error card instead of a black screen.
- `src/App.tsx`: Hydrates all stores, binds 13 Tauri event listeners, wires drag-and-drop (`onDragDropEvent` → `api.openExternalPaths`), renders `Sidebar`, `MainView`, `PlayerBar`, `NowPlayingView`, 4 bottom `vaul` drawers, `TagEditorDrawer`, `CommandPalette`, `Toaster`, and About/Updater dialog.
- `src/components/drawers/LyricsQueueDrawer.tsx`: Exports `SyncedLyricsPanel` and `WordSweepLine` (karaoke word-by-word luminance sweep with leading-edge soft bloom glow on `immersive` and `fullscreen` variants; scrollbars hidden).
- `src/components/layout/NowPlayingView.tsx`: Dedicated immersive & OS fullscreen player with `WideSpectrumCanvas` (48-bar live FFT via `fftHub`), centered cover fallback when no lyrics exist, and on-demand LRCLIB fetch button.
- `src/lib/shortcuts.ts -> useGlobalShortcuts()`: `Space` play/pause, arrow seek, `Ctrl+K` Command Palette, `E` toggle Exclusive Mode, etc.

---

## 5. Data Models, Schemas & API Contracts

### 5.1 SQLite Schema (`PRAGMA user_version = 3` in `src-tauri/src/library/db.rs`)

Database file: `<app_config_dir>/library.sqlite`. Migrations run automatically on `LibraryDb::open`:
- **v0 → v2 (`MIGRATE_TO_V2_SQL`):** Creates `.bak-v0` backup, rebuilds `tracks` adding `iso_area`, `iso_track_index`, `iso_start_lsn`, `iso_end_lsn`, preserves existing rows/favorites/playlists, updates unique index.
- **v2 → v3 (`MIGRATE_V2_TO_V3_SQL`):** `ALTER TABLE tracks` adds `composer`, `true_peak_dbtp`, `dr_score`, `album_dr_score`, `analyzed_at`, `canonical_album_key`, `edition_label`, `play_count`, `last_played_at`, `booklet_path`; creates `play_history` & `smart_playlists` tables and new indexes.

| Table | Key Columns / Notes |
| :--- | :--- |
| `watched_folders` | `path TEXT PRIMARY KEY` |
| `tracks` (38 cols) | `id PK`, `path`, `cue_start_frame`, `cue_end_frame`, `iso_area`, `iso_track_index`, `iso_start_lsn`, `iso_end_lsn`, `title`, `artist`, `album_artist`, `album`, `composer`, `track_number`, `disc_number`, `year`, `genre`, `codec`, `sample_rate`, `bit_depth`, `channels`, `bitrate_kbps`, `duration_ms`, `cover_path`, `is_favorite`, `replay_gain_track_db`, `replay_gain_album_db`, `replay_gain_peak`, `true_peak_dbtp`, `dr_score`, `album_dr_score`, `analyzed_at`, `canonical_album_key`, `edition_label`, `play_count`, `last_played_at`, `booklet_path`, `modified_secs` |
| `playlists` | `id PK`, `name TEXT NOT NULL UNIQUE` |
| `playlist_tracks` | `(playlist_id, track_id) PK`, `position`, FK `ON DELETE CASCADE` |
| `play_history` | `id PK`, `track_id FK CASCADE`, `played_at`, `duration_played_ms` |
| `smart_playlists` | `id PK`, `name UNIQUE`, `rules_json` (`FocusFilter`), `created_at`, `updated_at` |

**Indexes:**
- `idx_tracks_unique_key`: `UNIQUE ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1))`
- `idx_tracks_album`, `idx_tracks_artist`, `idx_tracks_favorite`, `idx_tracks_canonical_album`, `idx_tracks_dr`, `idx_tracks_play_count`, `idx_play_history_played_at (DESC)`.

### 5.2 Shared Types Serialization Split (Rust ↔ TypeScript)

| Naming Convention | Structs (`src-tauri/src/` ↔ `src/lib/types.ts`) |
| :--- | :--- |
| **`snake_case`** (no `rename_all`) | `AudioConfig`, `DspConfig`, `EqConfig`, `EqBand`, `MemoryPlayConfig`, `DsdPcmConfig`, `PcmToDsdConfig`, `ConvolutionConfig`, `CrossfeedConfig` |
| **`camelCase`** (`#[serde(rename_all = "camelCase")]`) | `TrackRecord`, `AlbumSummary`, `ArtistSummary`, `PlaylistSummary`, `FolderNode`, `LyricsPayload`, `SmartPlaylist`, `FocusFilter`, `PlayHistoryEntry`, `ListeningStats`, `TagEditPayload`, `M3uImportResult`, `FetchedLyricsResult`, `UpdateCheckResult`, `AnalysisProgress`, `AudioDeviceInfo`, `SignalPath`, `SignalNode`, `ClipTelemetry`, `PlayerSnapshot`, `QueueEntry`, `QueueOrigin`, `QueueSnapshot`, `AutoDjConfig`, `AutoDjSource`, `AutoDjSelectionMode`, `AutoDjUnit`, `TaskbarIslandConfig`, `CloseBehavior`, `IslandVisibilityMode`, `IslandDisplayMode`, `SpectrogramData`, `PersistedConfig` |
| **Lowercase strings / Tagged enums** | `RepeatMode` (`"off"\|"all"\|"one"`), `NodeStatus` (`"bitperfect"\|"enhanced"\|"shared"\|"bypassed"`), `AudioEngineEvent` (`tag = "type"`), `UpsamplingMode` (`"Off" \| "Integer2x" \| "Integer4x" \| { FixedRate: number }`) |

### 5.3 Tauri IPC Command Contract (92 Commands in `src-tauri/src/lib.rs`)

*(All commands are local-only; no authentication tokens. Errors return `Result<T, String>` via `.map_err(|e| e.to_string())`.)*

#### Playback & Auto-DJ (`commands/playback.rs` — 17)
| Command | Args | Returns | Purpose |
| :--- | :--- | :--- | :--- |
| `get_player_snapshot` | — | `PlayerSnapshot` | Hydrate playback state, `queueEntries`, `autoDjEnabled`, shuffle, repeat, position |
| `play_queue` | `trackIds: number[]`, `startIndex: number` | `void` | Replace queue (or preserve origins if IDs match), maintain Auto-DJ, play & sync gapless/SMTC |
| `play_next_in_queue` | `trackId: number` | `void` | Insert `User` track immediately after active index |
| `queue_last_in_queue` | `trackId: number` | `void` | Insert `User` track at end of upcoming `User` block (before `AutoDj` entries) |
| `remove_from_queue` | `index: number` | `QueueSnapshot` | Remove non-current entry, shift `currentIndex`, emit `player://queue-updated` |
| `toggle_play` | — | `void` | Play/pause toggle (starts current queue item if stopped) |
| `seek_track` | `positionMs: number` | `void` | Seek active track & update SMTC timeline |
| `next_track` | — | `void` | Centralized `AppState::advance_next_track`: advance, maintain Auto-DJ, play & emit |
| `prev_track` | — | `void` | Centralized `AppState::go_prev_track`: restart if `> 3000 ms`, else jump back & emit |
| `set_shared_volume` | `linear: number` | `void` | Set Shared mode software volume & save config |
| `set_shuffle` | `shuffle: boolean` | `void` | Toggle shuffle (disables Auto-DJ when enabling), re-sync gapless & emit `player://queue-updated` |
| `set_repeat` | `mode: RepeatMode` | `void` | Set repeat mode, clear cached shuffle pick & re-sync gapless preload |
| `get_auto_dj_config` | — | `AutoDjConfig` | Return current local Auto-DJ settings |
| `update_auto_dj_config` | `config: AutoDjConfig` | `AutoDjConfig` | Sanitize, save, replenish queue if enabled & emit `player://queue-updated` |
| `toggle_auto_dj` | `enabled: boolean` | `AutoDjConfig` | Enable (clears shuffle, fills `initialSize`) or disable (clears upcoming `AutoDj` entries) |
| `regenerate_auto_dj_upcoming` | — | `QueueSnapshot` | Clear upcoming `AutoDj` entries (keeps `User` tracks) and refill from SQLite |
| `seed_auto_dj_from_track` | `trackId: number` | `QueueSnapshot` | Start fresh queue seeded from `trackId` with Auto-DJ enabled |

#### Audio Settings (`commands/audio_settings.rs` — 22)
| Command | Args | Returns | Purpose |
| :--- | :--- | :--- | :--- |
| `list_audio_devices` | — | `AudioDeviceInfo[]` | Enumerate WASAPI endpoints & ASIO drivers |
| `get_audio_config` | — | `AudioConfig` | Return active engine audio config |
| `get_signal_path` | — | `SignalPath \| null` | Return live Signal Path node graph |
| `set_output_device` | `deviceId: string \| null` | `AudioConfig` | Set WASAPI or `asio:<CLSID>` device |
| `set_output_mode` | `mode: OutputMode` | `AudioConfig` | Switch `WasapiExclusive` / `Asio` / `WasapiShared` |
| `set_buffer_ms` | `bufferMs: number` | `AudioConfig` | Clamp `10..=200 ms` & apply |
| `set_dsd_mode` | `mode: DsdMode` | `AudioConfig` | Switch `DoP` / `NativeDsd` / `Pcm` |
| `set_upsampling` | `upsampling`, `filterPhase`, `filterRollOff`, `dither` | `AudioConfig` | Update resampler & dither (auto-sets `-3 dB` headroom if turning on from `0 dB`) |
| `open_asio_control_panel` | `deviceId: string \| null` | `void` | Invoke vendor ASIO control panel dialog with main HWND |
| `set_memory_play` | `memoryPlay: MemoryPlayConfig` | `AudioConfig` | Enable/disable RAM preload (clamps budget to `512`/`1024`/`2048 MB`) |
| `set_volume_mode` | `mode: VolumeMode` | `AudioConfig` | Switch `FixedFullScale` / `HardwareEndpoint` / `Software64BitDithered` |
| `set_exclusive_volume` | `volumeLinear: number` | `AudioConfig` | Adjust endpoint hardware scalar or live 64-bit dithered gain |
| `get_clip_telemetry` | — | `ClipTelemetry` | Poll `clipCount` and `peakDbfs` |
| `reset_clip_counter` | — | `ClipTelemetry` | Reset clip counter & emit `audio://clip-telemetry` |
| `open_external_paths` | `paths: string[]` | `number` | Handle drag-drop / Explorer files & folders |
| `get_taskbar_island_config` | — | `TaskbarIslandConfig` | Return Close-to-Tray & Taskbar Island settings |
| `update_taskbar_island_config` | `config: TaskbarIslandConfig` | `TaskbarIslandConfig` | Sanitize, save, emit `ui://taskbar-island-config` & sync overlay |
| `set_taskbar_island_expanded` | `expanded: boolean` | `void` | Dynamically expand/collapse Island HWND anchored to taskbar bottom |
| `set_taskbar_island_offset_x` | `offsetX: number \| null`, `persist?: boolean` | `TaskbarIslandConfig` | Clamp & move horizontal offset across taskbar width |
| `show_main_window` | `openSettings?: boolean` | `void` | Restore/unminimize/focus `main` (optionally opening `Tray & Island` tab) |
| `show_taskbar_island_menu` | — | `void` | Open native Win32 context menu on `taskbar-island` |
| `quit_app` | — | `void` | Cleanly shut down watcher & exit both windows |

#### DSP (`commands/dsp.rs` — 12)
| Command | Args | Returns | Purpose |
| :--- | :--- | :--- | :--- |
| `set_dsp_bypass` | `bypass: boolean` | `AudioConfig` | Toggle Hard Bit-Perfect Bypass |
| `update_eq` | `eq: EqConfig` | `AudioConfig` | Update 10-band EQ (smart `-3 dB` headroom default on enable) |
| `set_headroom_db` | `headroomDb: number` | `AudioConfig` | Clamp `-6.0..=0.0 dB` ISP guard |
| `set_replaygain_mode` | `mode: ReplayGainMode` | `AudioConfig` | Set `Off` / `Track` / `Album` |
| `import_autoeq` | `path: string` | `AudioConfig` | Parse AutoEQ `.txt` & disable hard bypass |
| `export_autoeq` | `path: string` | `void` | Write current EQ curve as AutoEQ `.txt` |
| `set_dsd_pcm_config` | `dsdPcm: DsdPcmConfig` | `AudioConfig` | Set target rate (`88.2/176.4/352.8k`), LPF (`24/30/50k`), gain (`0/+6 dB`) |
| `set_pcm_to_dsd` | `pcmToDsd: PcmToDsdConfig` | `AudioConfig` | Configure Sigma-Delta modulator rate & order |
| `load_convolution_ir` | `path: string` | `AudioConfig` | Load & validate `.wav` IR (mono/stereo/4ch), auto-enables & smart `-3 dB` headroom |
| `set_convolution_config` | `enabled: boolean`, `gainDb: number` | `AudioConfig` | Toggle IR convolution & clamp gain `-12..=+6 dB` |
| `clear_convolution_ir` | — | `AudioConfig` | Disable & clear loaded IR |
| `set_crossfeed_config` | `crossfeed: CrossfeedConfig` | `AudioConfig` | Configure BS2B preset or custom `fcut_hz`/`feed_db` |

#### Library (`commands/library.rs` — 38)
| Group | Commands |
| :--- | :--- |
| **Folders & Scan** | `get_watched_folders()`, `add_music_folder(path)`, `remove_music_folder(path)`, `rescan_library()` |
| **Browse & Search** | `get_albums()`, `get_album_tracks(album, albumArtist)`, `get_album_editions(canonicalKey)`, `get_artists()`, `get_all_tracks()`, `get_favorite_tracks()`, `get_folder_tree()`, `get_tracks_in_folder(folder)`, `search_library(query)`, `query_focus_tracks(filter)` |
| **Favorites & Playlists** | `toggle_favorite(trackId)`, `get_playlists()`, `create_playlist(name)`, `delete_playlist(playlistId)`, `add_track_to_playlist(playlistId, trackId)`, `remove_track_from_playlist(playlistId, trackId)`, `get_playlist_tracks(playlistId)` |
| **Smart Playlists & M3U8** | `get_smart_playlists()`, `create_smart_playlist(name, filter)`, `delete_smart_playlist(id)`, `get_smart_playlist_tracks(id)`, `import_m3u8_playlist(path)`, `export_m3u8_playlist(playlistId, path)` |
| **Lyrics** | `get_lyrics(trackId)`, `fetch_and_save_lyrics(trackId, saveLocal)` *(async opt-in LRCLIB)* |
| **Loudness & DR** | `start_loudness_scan(force)`, `cancel_loudness_scan()`, `analyze_single_track(trackId)` |
| **Tags & Cover** | `edit_track_tags(trackId, payload)`, `stage_cover_preview(sourcePath)` |
| **History & Stats** | `get_play_history(limit)`, `get_listening_stats()` |
| **Updater** | `check_for_updates()`, `install_update(installerUrl, installerName, checksumsUrl)` *(async opt-in GitHub)* |

#### Analysis (`commands/analysis.rs` — 3)
| Command | Args | Returns | Purpose |
| :--- | :--- | :--- | :--- |
| `subscribe_fft` | `generation: number`, `channel: Channel<number[]>` | `void` | Register active FFT binary stream slot |
| `unsubscribe_fft` | `generation: number` | `void` | Clear slot if `generation >= current` |
| `inspect_spectrogram` | `trackId: number` | `SpectrogramData` | Async offline 256×128 spectrogram & cutoff estimate |

### 5.4 Backend → Frontend Events & Binary Channel

| Event / Channel | Payload | Emitted From |
| :--- | :--- | :--- |
| `player://state-changed` | `PlaybackState` | `vesper-event-bridge` |
| `player://track-changed` | `TrackRecord` | `playback.rs`, `vesper-event-bridge`, tray, `smtc.rs`, `open_paths.rs` |
| `player://queue-updated` | `QueueSnapshot` | `AppState::emit_queue_updated` (all queue/Auto-DJ mutations, transitions, `open_paths.rs`) |
| `player://progress` | `number` (`positionMs`) | `vesper-progress-tick` (100 ms), track transitions |
| `audio://signal-path` | `SignalPath` | `vesper-event-bridge` |
| `audio://clip-telemetry` | `ClipTelemetry` | `vesper-progress-tick` (300 ms), `vesper-event-bridge`, `reset_clip_counter` |
| `audio://device-lost` | `{ deviceId, reason }` | `vesper-event-bridge` |
| `audio://devices-changed` | `()` | `vesper-event-bridge` |
| `audio://notice` | `{ level, message }` | `vesper-event-bridge` (mapped to `sonner` toast) |
| `audio://error` | `string` | `vesper-event-bridge` |
| `library://scan-progress` | `ScanProgress` | `vesper-scanner` |
| `library://analysis-progress` | `AnalysisProgress` | `vesper-r128-dr` |
| `library://updated` | `number` (total or `0`) | `vesper-scanner`, `remove_music_folder`, `edit_track_tags`, DR worker |
| `ui://taskbar-island-config` | `TaskbarIslandConfig` | `update_taskbar_island_config`, `set_taskbar_island_offset_x`, Island menu |
| `ui://main-visibility` | `boolean` | `hide_main_to_tray`, `restore_main_window` (pauses main FFT when hidden) |
| `ui://island-visibility` | `boolean` | `taskbar_island::tick_island_visibility_and_zorder` / `hide_island_hwnd` |
| `ui://island-hover` | `boolean` | `taskbar_island::poll_cursor_hover_and_hit_test` / `set_expanded` / `hide_island_hwnd` |
| `ui://open-island-settings` | `()` | `restore_main_window(app, true)` |
| `Channel<Vec<u8>>` | 64-byte FFT magnitude array | `vesper-fft-stream` (~45 fps) via per-window `subscribe_fft` |

---

## 6. Configuration, Environment & Commands

### Environment Variables & Runtime Files

- **`TAURI_DEV_HOST`** *(optional)*: Read by `vite.config.ts` to bind Vite HMR host for remote/network debugging. No API keys or secrets exist anywhere in the repo.
- **`<app_config_dir>/config.json`**: `PersistedConfig` (`audio` + `watchedFolders` + `#[serde(default)] autoDj` + `#[serde(default)] taskbarIsland`), written atomically via `config.json.tmp` + rename (`src-tauri/src/config.rs`).
- **`<app_config_dir>/library.sqlite`**: SQLite v3 music library (`.bak-v0` created automatically if migrating from v0).
- **`<app_cache_dir>/covers/<fnv1a64>.<ext>`**: Cached cover art permitted by `assetProtocol.scope`.

### CLI Commands (Windows PowerShell)

```powershell
# Install frontend dependencies
npm ci

# Run app in dev mode (Vite on :1420 + Rust backend w/ opt-level 3 deps)
npm run tauri dev

# Type-check & build frontend bundle (dist/)
npm run build

# Strict Rust lint
cd src-tauri; cargo clippy --all-targets -- -D warnings

# Run unit & integration test suites (skips hardware WASAPI tests if no endpoint)
cd src-tauri; cargo test

# Run heavy resampler precision & throughput benchmark suite (release mode)
cd src-tauri; cargo test --release --test resampler_precision_tests -- --ignored --nocapture

# Build production Windows installer (.exe NSIS / .msi)
npm run tauri build
```

**CI (`.github/workflows/ci.yml`):** Runs on `windows-latest` for pushes/PRs to `main`: `npm ci`, `npm run build`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and `cargo test --release --test resampler_precision_tests -- --ignored --nocapture`.

---

## 7. Coding Conventions & Patterns

- **Real-Time Audio Safety:** Zero heap allocation and zero blocking mutex locks inside `run_wasapi_render_loop` (`wasapi_out.rs`) and `asio_buffer_switch` (`asio_out.rs`). Share state exclusively via atomics (`RtControl`, `DspLiveHandles`) and lock-free `ringbuf`.
- **Unsafe & Panic Discipline:** Every `unsafe` block must carry a `// SAFETY:` justification. `unsafe_op_in_unsafe_fn = "warn"` and `clippy::all = "warn"` are enabled in `src-tauri/Cargo.toml`. No new `unwrap()` in production paths; wrap C/COM callbacks with `std::panic::catch_unwind`.
- **Error Handling:** Typed `thiserror` enums (`AudioError`, `LibraryError`); convert to `String` only at Tauri IPC boundaries. Surface runtime notices/errors in UI using `sonner` toasts (never `alert()`).
- **UI 5-Repo Discipline:** Restrict UI strictly to `shadcn/ui`, `lucide-react` (`strokeWidth={1.5}` uniformly), `cmdk`, `sonner`, and `vaul`.
- **Design Tokens (`src/styles/globals.css`):** Obsidian `#0A0B0D` canvas, `#111317` surface, `#272A30` / `rgba(255,255,255,0.08)` hairline borders, `#F3F4F6` primary text, `#8A8F98` secondary text, `#818CF8` Twilight Indigo accent, `#34D399` Bit-Perfect emerald, `#60A5FA` Enhanced blue. Apply `.tabular-mono` (`font-variant-numeric: tabular-nums`) on all dynamic counters/time/rates/dB.
- **React Rendering Hygiene:** Keep high-frequency 10 Hz subscriptions isolated in `useProgressStore`. Use `@tanstack/react-virtual` for track/album lists. Feed canvases via `fftHub` refs (zero React re-renders per FFT frame).
- **Testing Conventions:** Place pure unit tests inline in `#[cfg(test)]` (e.g., `dst.rs`, `crossfeed.rs`, `state.rs`); put multi-module/integration/stress tests in `src-tauri/tests/`. Guard hardware WASAPI tests with `HARDWARE_LOCK` and skip cleanly when `list_output_devices()` is empty.

---

## 8. Critical Constraints, Gotchas & Tech Debt

1. **MinGW Toolchain Requirements (`src-tauri/Cargo.toml`):** Keep `crate-type = ["rlib"]` (MinGW `x86_64-pc-windows-gnu` compatibility; do not add `cdylib`/`staticlib`) and `[profile.dev.package."*"] opt-level = 3` (without it, `symphonia`/`rubato`/`rustfft` cannot keep up with real-time audio in debug builds).
2. **Confirmed DSP Bug — `src-tauri/src/audio/dsp/crossfeed.rs` (lines 95–98):**
   ```rust
   let hi_l = self.a0_hi * l_in + self.a1_hi * self.last_hi[0] + self.b1_hi * self.last_hi[0];
   let hi_r = self.a0_hi * r_in + self.a1_hi * self.last_hi[1] + self.b1_hi * self.last_hi[1];
   self.last_hi[0] = l_in * 0.0 + hi_l;
   self.last_hi[1] = r_in * 0.0 + hi_r;
   ```
   `a1_hi` multiplies previous output `last_hi` instead of previous input `x[n-1]`, alongside dead `l_in * 0.0` / `r_in * 0.0` terms. Current unit tests check LF > HF bleed ratio and pass despite this mis-wired feedforward term—audit carefully before modifying.
3. **`ureq 3.6` Native-TLS Runtime Panic (`src-tauri/src/platform/updater.rs`):** Because `ureq` uses `default-features = false, features = ["native-tls", "gzip", "json"]`, calling `ureq::Agent::new_with_defaults()` panics at runtime (`0xc0000409`). Any new HTTPS code **must** call `platform::updater::build_https_agent()`.
4. **ASIO Backend Limits (`src-tauri/src/audio/output/asio_out.rs`):** Marked `(Beta)` in UI. Only **one concurrent ASIO stream** is permitted (`ASIOCallbacks` lacks user data; guarded by global `ACTIVE_ASIO_CTX` / atomic state). Stays on STA COM with a 5 ms message pump. Live driver callbacks have **not** been tested against physical ASIO DAC hardware (only ABI vtable & `write_asio_channels` unit tests exist).
5. **Compressed DSD Format Limits:**
   - SACD `.iso` (`audio/decoder/sacd/dst.rs`): Supports **uncompressed DSD only**. DST-compressed frames (`DSTCoded == 1`) return `AudioError::UnsupportedDst` (`"DST-compressed SACD is not supported yet"`).
   - WavPack DSD (`audio/decoder/wavpack_dec.rs`): Supports **mode 0 (uncompressed) only**.
6. **Library Scaling & Artist Consolidation Debt (`src-tauri/src/library/db.rs`):**
   - `get_album_tracks()` fetches all rows via `TRACK_SELECT` and filters in Rust using `.trim().to_lowercase()` for full Unicode Vietnamese case-folding (`NỔ`/`Nổ`) because SQLite's built-in `LOWER()` is ASCII-only — `O(N)` per album click.
   - `get_artists()` still uses plain SQL `GROUP BY album_artist`, unlike `get_albums()` which applies Union-Find (`DisjointSet`) consolidation.
7. **IPC Casing Split:** `AudioConfig` & nested DSP config structs serialize as **`snake_case`**; library, player, signal-path, and telemetry structs serialize as **`camelCase`**. Always cross-check `src/lib/types.ts` before adding fields.
8. **React Hook Order & Blank-Screen Guard (`src/components/layout/MainView.tsx`, `src/main.tsx`):** All hooks in `MainView.tsx` must stay above the empty-library early return (fixed in v0.4.7 after causing a startup blank screen). Keep the top-level `ErrorBoundary` in `src/main.tsx`.
9. **FFT Channel Race Protection (`src/lib/fftHub.ts` & `src-tauri/src/state.rs -> VersionedSlot`):** Unsubscribe is debounced by `200 ms` and guarded by a monotonic `generation` counter so `PlayerBar` ↔ `NowPlayingView` mount swaps never cancel the live spectrum stream.
10. **Strict `assetProtocol.scope`:** Locked to `["$APPCACHE/covers/**"]` in `src-tauri/tauri.conf.json`. Never pass raw arbitrary filesystem paths to `convertFileSrc()`; stage them through `commands/library.rs -> stage_cover_preview()` first.
11. **Virtual Tracks & Unindexed External Playback:**
    - `library/tag_editor.rs -> write_track_tags()` enforces read-only protection on `.cue` and SACD `.iso` tracks.
    - Unindexed audio files launched via Explorer / drag-drop (`platform/open_paths.rs`) receive negative temp IDs (`-1, -2, ...`), so DB-backed actions (favorites, lyrics, tag editing) cannot match them in SQLite.
12. **Minor Rough Edges Observed:**
    - `src-tauri/src/audio/engine/session.rs` (lines 55, 65, 165) and `orchestrator.rs` (line 56) contain UTF-8 mojibake em-dashes (`â€”`) in user-facing notice strings.
    - `style-src 'unsafe-inline'` in `src-tauri/tauri.conf.json` is retained solely because `@tanstack/react-virtual` and karaoke sweep gradients emit runtime inline `style` attributes (see `docs/SECURITY_CSP.md`).
    - `src/components/drawers/TagEditorDrawer.tsx` cannot pre-populate existing embedded lyrics on open (initializes `lyrics` state to `""`).
