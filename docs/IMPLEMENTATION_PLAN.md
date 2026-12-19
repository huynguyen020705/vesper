# IMPLEMENTATION_PLAN.md — Vesper (Local Audiophile Music Player)

> **Trạng thái:** Phase 1 — Kiến trúc & Kế hoạch (Chờ duyệt trước khi triển khai Phase 2)  
> **Nền tảng mục tiêu:** Windows 10/11 (x64) · **Framework:** Tauri v2 (`2.13.x`) + Rust + React 19 / TypeScript / Tailwind CSS v4  
> **Môi trường phát triển đã xác minh:** `rustc 1.100.1` · `cargo 1.100.1` · `node v26.13.0` · `npm 11.20.0`

---

## 1. Tổng quan & Định danh ứng dụng (Vesper Branding)

### 1.1 Định danh kỹ thuật
| Thuộc tính | Giá trị |
| :--- | :--- |
| **Tên ứng dụng** | `Vesper` |
| **Window title** | `Vesper` |
| **App identifier** | `com.vesper.audio` |
| **Binary / Package name** | `vesper` |
| **Kiến trúc xử lý âm thanh** | 100% Native Rust (tuyệt đối không dùng HTML5 `<audio>` hay Web Audio API) |
| **Mô hình phát nhạc** | Lock-free SPSC RingBuffer + WASAPI Exclusive (Event-Driven) / Shared fallback |

### 1.2 Quy trình tích hợp Logo (`logo/vesper-logo.png`)
Đã kiểm tra file gốc hiện có tại `d:\Vesper\logo\vesper-logo.png`:
- **Kích thước thực tế:** `1722 × 1709 px`, định dạng `Format32bppArgb` (RGBA PNG).
- **Thiết kế:** Hình squircle nền matte obsidian bo góc, 6 lớp cánh chữ `V` màu silver-white, xung windowed-sinc (damped impulse) ở trung tâm, và viên kim cương màu Twilight Indigo (`#818CF8`) tại đỉnh chữ `V`.

> **Lưu ý kỹ thuật quan trọng (Non-Square Logo Pitfall):** File gốc `1722 × 1709` lệch **13 px** (không phải hình vuông tuyệt đối). Công cụ `npx tauri icon` yêu cầu ảnh nguồn **vuông 1:1** để xuất bộ `.ico`/`.png` sắc nét và không báo lỗi hoặc méo tỷ lệ.  
> Trong **Phase 3**, chúng ta sẽ giữ nguyên bản gốc `logo/vesper-logo.png` và chạy bước tiền xử lý đệm đối xứng nền trong suốt (symmetric pad) lên `1722 × 1722` rồi downsample chất lượng cao (Lanczos3) về `1024 × 1024` tại `assets/vesper-logo-square.png` trước khi chạy `npx tauri icon assets/vesper-logo-square.png`.

| Asset đích | Kích thước / Định dạng | Mục đích sử dụng |
| :--- | :--- | :--- |
| `logo/vesper-logo.png` | `1722 × 1709` RGBA | File nguồn gốc (giữ nguyên, không ghi đè) |
| `assets/vesper-logo-square.png` | `1024 × 1024` RGBA | Ảnh nguồn vuông chuẩn cho lệnh `tauri icon` |
| `src-tauri/icons/*` | `.ico`, `.icns`, `32x32`, `128x128`, `128x128@2x`, `Square*Logo.png` | Taskbar Windows, Window icon, Installer (NSIS/MSI) — sinh tự động bởi `tauri icon` |
| `src-tauri/icons/tray-mono.png` | `32 × 32` / `64 × 64` RGBA | Tray Icon đơn sắc sắc nét trên HiDPI |
| `src/assets/vesper-logo.png` | `128 × 128` RGBA tối ưu | Góc trên cùng Sidebar (`26px` kèm wordmark `Vesper` sans-serif tracking nhẹ) & trang About |
| `src/assets/vesper-mark.svg` | Vector SVG | Biểu tượng chữ `V` sóng âm tối giản (monochrome/indigo accent) cho Empty State watermark, Splash/Loading state và Tray preview |

### 1.3 Hệ màu đồng bộ theo Logo (Design Tokens)
Phong cách: **Minimalist Dark Mode** lấy cảm hứng từ **Linear** — bố cục sạch, khoảng thở rộng, viền hairline mảnh, tương phản cao.

| CSS Token | Giá trị | Vai trò sử dụng |
| :--- | :--- | :--- |
| `--bg-obsidian` | `#0A0B0D` | Nền chính toàn ứng dụng |
| `--bg-surface` | `#111317` | Bề mặt nổi: Sidebar, Card, Floating Player Bar, `vaul` Drawer, `cmdk` Palette |
| `--bg-surface-hover` | `#171A20` | Trạng thái hover của hàng bài hát / mục điều hướng |
| `--border-hairline` | `#272A30` / `rgba(255, 255, 255, 0.08)` | Viền chia vùng siêu mảnh `1px`, divider bảng |
| `--text-primary` | `#F3F4F6` | Silver-White: tiêu đề, tên bài hát, chỉ số chính |
| `--text-secondary` | `#8A8F98` | Nhãn phụ, tên nghệ sĩ, album, metadata |
| `--accent-indigo` | `#818CF8` | **Primary Accent (Twilight Indigo)** từ điểm nhấn đáy chữ `V` — dùng tiết chế cho thanh Seekbar active, trạng thái nút bật, highlight trong `cmdk`, đường nhấn FFT |
| `--status-bitperfect` | `#34D399` | Emerald Green: **Bit-Perfect / WASAPI Exclusive Active** |
| `--status-enhanced` | `#60A5FA` | Azure Blue: **Enhanced / Upscaled / DSP Active** |
| `--status-warn` | `#FBBF24` | Amber: **WASAPI Shared / Fallback / Clipping Warning** |
| `--status-error` | `#F87171` | Đỏ dịu: lỗi thiết bị / mất kết nối DAC |

### 1.4 Typography
- **UI Sans-Serif:** `Inter` (hoặc `Geist`) — tracking `-0.015em` cho tiêu đề, `0.06em` cho wordmark `Vesper` và micro-labels viết hoa (`FLAC · 24-BIT / 192KHZ`).
- **Numeric / Technical Mono:** `JetBrains Mono` (hoặc `Geist Mono`) kết hợp bắt buộc `font-variant-numeric: tabular-nums;` cho mọi con số biến động: thời gian phát (`02:41 / 04:18`), sample rate, bit depth, bitrate, gain EQ (dB), tần số (Hz/kHz) — triệt tiêu hoàn toàn hiện tượng giật layout.

---

## 2. Cấu trúc thư mục Tauri v2 + React (`d:\Vesper`)

```text
d:\Vesper\
├── IMPLEMENTATION_PLAN.md          # Tài liệu kiến trúc Phase 1 (file này)
├── logo/
│   └── vesper-logo.png             # Logo gốc 1722×1709 RGBA (bảo toàn)
├── assets/
│   └── vesper-logo-square.png      # Ảnh vuông 1024×1024 dùng làm đầu vào `tauri icon` (tạo ở Phase 3)
├── package.json                    # Dependencies Frontend & Tauri CLI scripts
├── tsconfig.json
├── vite.config.ts                  # Vite + @tailwindcss/vite
├── components.json                 # Cấu hình shadcn/ui (Tailwind v4, path alias @/*)
├── index.html
│
├── src-tauri/
│   ├── Cargo.toml                  # Dependencies Rust (pin Tauri v2 stable 2.13.x)
│   ├── build.rs                    # tauri_build::build()
│   ├── tauri.conf.json             # productName: "Vesper", identifier: "com.vesper.audio"
│   ├── capabilities/
│   │   └── default.json            # Quyền tối thiểu (least-privilege ACL)
│   ├── icons/                      # Bộ icon sinh từ `npx tauri icon` + tray-mono.png
│   │   ├── icon.ico
│   │   ├── icon.icns
│   │   ├── 32x32.png
│   │   ├── 128x128.png
│   │   ├── 128x128@2x.png
│   │   └── tray-mono.png
│   └── src/
│       ├── main.rs                 # Entry point gọi vesper_lib::run()
│       ├── lib.rs                  # Khởi tạo Tauri app, plugins, tray, managed state, IPC handlers
│       ├── events.rs               # Định nghĩa payload & emitter (tiết lưu tần suất tiến trình/FFT)
│       ├── config.rs               # Lưu/nạp cấu hình âm thanh, thư mục nhạc, EQ presets (JSON)
│       │
│       ├── audio/
│       │   ├── mod.rs
│       │   ├── engine.rs           # Orchestrator, state machine, lifecycle của các luồng audio
│       │   ├── types.rs            # AudioFormat, AudioConfig, PlaybackState, TrackSource, DspConfig
│       │   ├── signal_path.rs      # Dựng SignalPathNode[] thời gian thực & phân loại BitPerfect/Enhanced/Shared
│       │   ├── decoder/
│       │   │   ├── mod.rs          # Unified AudioDecoder trait + format router
│       │   │   ├── symphonia_dec.rs# FLAC, WAV, ALAC, AIFF, MP3, OGG Vorbis, Opus (symphonia-opus)
│       │   │   ├── dsd.rs          # Parser .dsf/.dff + DoP v1.1 (0x05/0xFA) + FIR DSD-to-PCM decimator
│       │   │   └── cue.rs          # Parser .cue sheet (UTF-8/CP1252/Shift-JIS) & virtual track offsets
│       │   ├── dsp/
│       │   │   ├── mod.rs          # Chuỗi DSP có công tắc bypass cứng
│       │   │   ├── bypass.rs       # Kiểm tra Bit-Perfect Bypass (tắt EQ, ReplayGain, Resampler, software vol)
│       │   │   ├── replaygain.rs   # Track / Album / Off gain + true-peak guard
│       │   │   ├── eq.rs           # 10-band Parametric EQ (biquad TDF-II f64) + Preamp + AutoEQ .txt import/export
│       │   │   ├── resampler.rs    # rubato SincFixedIn/SincFixedOut (Off, 2x, 4x, Fixed 96/192/384kHz; Linear/Min Phase, Steep/Gentle)
│       │   │   └── dither.rs       # TPDF dithering + tùy chọn noise shaping (f64/f32 -> i24/i16)
│       │   ├── output/
│       │   │   ├── mod.rs          # DeviceInfo, OutputMode, FormatNegotiationResult
│       │   │   ├── wasapi_out.rs   # WASAPI Exclusive (Event-Driven) & Shared fallback, is_format_supported, auto sample-rate switch
│       │   │   └── device_monitor.rs# IMMNotificationClient + phát hiện rút nóng DAC (AUDCLNT_E_DEVICE_INVALIDATED)
│       │   └── analysis/
│       │       ├── mod.rs
│       │       └── fft.rs          # rustfft real-time 2048-pt Hann (30-60fps) + offline full-track Spectrogram Inspector
│       │
│       ├── library/
│       │   ├── mod.rs
│       │   ├── db.rs               # rusqlite (WAL mode, FTS5 search, tracks/albums/artists/folders/playlists/favorites/cue)
│       │   ├── scanner.rs          # lofty metadata, cover art cache (content-hash), ReplayGain tags, multi-folder scan
│       │   ├── watcher.rs          # notify watcher (debounced incremental add/modify/remove)
│       │   └── lyrics.rs           # Parser file .lrc cùng tên & embedded synced lyrics (SYLT/USLT/LYRICS)
│       │
│       └── commands/
│           ├── mod.rs
│           ├── playback.rs         # play, pause, seek, next, prev, queue, gapless preload
│           ├── audio_settings.rs   # list_devices, set_output_device, toggle_exclusive, set_buffer_ms, set_upsampling
│           ├── dsp.rs              # set_bypass, update_eq, import_autoeq, export_autoeq, set_replaygain
│           ├── library.rs          # add_folder, scan_library, query albums/artists/folders/tracks, search, playlists, favorites
│           └── analysis.rs         # start/stop FFT channel stream, inspect_spectrogram (offline), get_signal_path
│
└── src/
    ├── main.tsx
    ├── App.tsx                     # Root layout, Toaster (sonner), CommandPalette (cmdk), Keyboard shortcuts
    ├── assets/
    │   ├── vesper-logo.png         # 128×128 dùng cho Sidebar & About
    │   └── vesper-mark.svg         # Vector V sóng âm tối giản cho Empty State & Loading
    ├── styles/
    │   └── globals.css             # Tailwind v4 @theme với Vesper color tokens & tabular-nums helpers
    ├── components/
    │   ├── ui/                     # shadcn/ui: slider, switch, select, tabs, badge, tooltip, context-menu, scroll-area, button, separator
    │   ├── layout/
    │   │   ├── Sidebar.tsx         # Vùng 1: Logo Vesper, nút Ctrl+K, nav, watched folders
    │   │   ├── MainView.tsx        # Vùng 2: Header tabs + điều phối view chính
    │   │   ├── PlayerBar.tsx       # Vùng 3: Bottom Floating Player Bar
    │   │   └── EmptyState.tsx      # Watermark vesper-mark.svg + CTA thêm thư mục nhạc
    │   ├── library/
    │   │   ├── AlbumGrid.tsx       # Lưới bìa album tối giản + chi tiết album
    │   │   ├── ArtistList.tsx      # Danh sách nghệ sĩ & discography
    │   │   ├── FolderTree.tsx      # Cây thư mục gốc trên ổ đĩa
    │   │   ├── TrackListVirtual.tsx# Bảng bài hát 60fps bằng @tanstack/react-virtual
    │   │   └── PlaylistsView.tsx   # Playlists & Favorites
    │   ├── drawers/                # 3 Drawer trượt mượt bằng vaul
    │   │   ├── AudioOutputDrawer.tsx           # DAC, Exclusive/Shared, Buffer ms, Upscaling, Filter, Dither
    │   │   ├── SignalPathSpectrogramDrawer.tsx # Luồng tín hiệu Bit-Perfect/Enhanced & Spectrogram Inspector
    │   │   └── EqLyricsQueueDrawer.tsx         # 10-band Parametric EQ (AutoEQ), Synced Lyrics (.lrc), Play Queue
    │   ├── command/
    │   │   └── CommandPalette.tsx  # cmdk (Ctrl+K): tìm nhạc + điều khiển audio nhanh
    │   └── visualizer/
    │       ├── MiniSpectrumCanvas.tsx # 24-bar FFT tối giản trên Player Bar (vẽ trực tiếp Canvas 2D)
    │       └── SpectrogramCanvas.tsx  # Phổ tần số thời gian (heat/indigo-viridis scale) để soi lossless thật/giả
    ├── stores/                     # Zustand tách store độc lập để cô lập re-render tần số cao
    │   ├── usePlayerStore.ts       # Track hiện tại, trạng thái phát, queue
    │   ├── useProgressStore.ts     # Seekbar position (tách riêng — chỉ component Seekbar subscribe)
    │   ├── useAudioConfigStore.ts  # DAC, Exclusive, Upscaling, DSP, Signal Path
    │   ├── useLibraryStore.ts      # Albums, Artists, Folders, Tracks, Search filter
    │   └── useUiStore.ts           # Active view, active vaul drawer, cmdk open state
    └── lib/
        ├── tauri.ts                # Typed wrappers cho invoke() & Channel/listen()
        ├── shortcuts.ts            # Global in-app keyboard shortcuts handler
        ├── format.ts               # Định dạng thời gian, sample rate, badge `FLAC · 24-BIT / 192KHZ`
        └── utils.ts                # cn() (clsx + tailwind-merge)
```

---

## 3. Danh sách Cargo Crates & NPM Packages chính xác

> **Lưu ý về phiên bản Tauri:** Đã ghim rõ **Tauri v2 stable (`2.13.x`)**, tuyệt đối không kéo bản `3.0.0-alpha.*`.

### 3.1 Cargo Crates (`src-tauri/Cargo.toml`)
| Crate | Phiên bản | Features chính | Vai trò trong Vesper |
| :--- | :--- | :--- | :--- |
| `tauri` | `2.13` | `tray-icon`, `image-png` | Desktop shell, IPC, Channel stream, System Tray |
| `tauri-build` | `2.8` | — | Build script cho Tauri v2 (`build-dependencies`) |
| `tauri-plugin-dialog` | `2.9` | — | Hộp thoại chọn thư mục nhạc & nhập/xuất AutoEQ `.txt` |
| `tauri-plugin-window-state` | `2.5` | — | Lưu/khôi phục kích thước & vị trí cửa sổ |
| `tauri-plugin-global-shortcut` | `2.4` | — | Phím media toàn cục (tùy chọn bổ trợ) |
| `tauri-plugin-single-instance` | `2.5` | — | Đảm bảo chỉ chạy 1 tiến trình Vesper duy nhất |
| `tauri-plugin-opener` | `2.7` | — | Mở thư mục chứa file nhạc trong Explorer |
| `symphonia` | `0.5` *(kiểm chứng tương thích `symphonia-opus` trước khi chốt `0.5`/`0.6`)* | `all`, `opt-simd` | Giải mã FLAC, WAV, ALAC, AIFF, MP3, OGG Vorbis (tăng tốc SSE/AVX) |
| `symphonia-opus` | `0.1` | — | Giải mã Opus thuần Rust (RFC 6716 / 7845 / 8251), zero FFI |
| `wasapi` | `0.28` | — | Xuất âm thanh **WASAPI Exclusive (Event-Driven)** & Shared, `is_format_supported` |
| `rubato` | `5.1` | `fft_resampler` | Upsampling/Resampling Windowed Sinc (`SincFixedIn` / `SincFixedOut`) chống aliasing |
| `ringbuf` | `0.6` | `std` | Lock-free SPSC ring buffer tách Decoder/DSP khỏi Real-Time Audio Thread |
| `lofty` | `0.26` | `id3v2_compression_support` | Đọc tag metadata, ảnh bìa nhúng, ReplayGain, lời bài hát nhúng |
| `rusqlite` | `0.44` | `bundled`, `fts5` | Cơ sở dữ liệu SQLite nhúng siêu nhanh (WAL mode + Full-Text Search) |
| `notify` | `9.0` | — | Theo dõi thay đổi thư mục nhạc theo thời gian thực |
| `rustfft` | `6.4` | — | Biến đổi FFT thời gian thực (spectrum analyzer) & offline spectrogram |
| `parking_lot` | `0.13` | — | Khóa đồng bộ nhẹ chỉ dùng ở Control/Library Thread (**cấm dùng trong RT loop**) |
| `crossbeam-channel` | `0.5` | — | Kênh lệnh không khóa giữa Control Thread và Decoder Thread |
| `tokio` | `1` | `rt-multi-thread`, `sync`, `time`, `macros` | Runtime bất đồng bộ cho IPC, Library scan & debouncing |
| `serde` / `serde_json` | `1` | `derive` | Tuần tự hóa IPC payload, Signal Path, cấu hình JSON |
| `thiserror` | `2` | — | Định nghĩa lỗi có kiểu rõ ràng (`AudioError`, `LibraryError`) |
| `windows` | *(khớp version phụ thuộc của `wasapi = "0.28"`)* | `Win32_System_Threading`, `Win32_Media_Audio`, `Win32_System_Com` | Đăng ký MMCSS `"Pro Audio"` cho RT Thread & `IMMNotificationClient` theo dõi rút nóng DAC |

> **DSD (`.dsf` / `.dff`):** Viết bộ parser nội bộ (`decoder/dsd.rs`) thuần Rust không cần phụ thuộc nặng bên ngoài — hỗ trợ đầy đủ **DoP v1.1** (marker xen kẽ `0x05` / `0xFA` trên container 24-bit PCM khi DAC hỗ trợ) và bộ lọc decimation FIR đa bậc **DSD-to-PCM** (`f64`) khi DAC hoặc chế độ output không nhận DoP.

### 3.2 NPM Packages (`package.json`) — Ánh xạ chính xác bộ 5 Repo bắt buộc
| Package | Phiên bản | Repo / Vai trò |
| :--- | :--- | :--- |
| `react` / `react-dom` | `^19.1.10` | UI Framework |
| `vite` | `^8.4.4` | Dev server & bundler siêu nhanh |
| `tailwindcss` / `@tailwindcss/vite` | `^4.3.5` | Styling v4 (`@theme` CSS variables) |
| `typescript` | `^5.8` | Kiểm tra kiểu tĩnh |
| `@tauri-apps/api` | `^2.13.0` | IPC `invoke`, `listen`, `Channel` |
| `@tauri-apps/cli` | `^2.13.1` | Chạy `tauri dev`, `tauri build`, `tauri icon` |
| `@tauri-apps/plugin-dialog` | `^2.9.0` | Chọn thư mục nhạc / file AutoEQ |
| `@tauri-apps/plugin-window-state` | `^2.5.1` | Khôi phục trạng thái cửa sổ |
| `@tauri-apps/plugin-global-shortcut` | `^2.4.1` | Phím tắt toàn cục |
| **1. `shadcn-ui/ui`** (`clsx`, `tailwind-merge`, `class-variance-authority`, `@radix-ui/react-slider`, `react-switch`, `react-select`, `react-tabs`, `react-tooltip`, `react-context-menu`, `react-scroll-area`, `react-dialog`, `react-separator`) | `latest` | Toàn bộ component nền tảng: Sidebar, Tabs, Slider (Seekbar/Volume/EQ), Switch (Exclusive Mode), Select (DAC/Sample Rate), Badge định dạng, Tooltip, ContextMenu, ScrollArea |
| **2. `lucide-icons/lucide`** (`lucide-react`) | `^1.94.0` | Bộ icon **duy nhất** trên toàn bộ Vesper, thống nhất `strokeWidth={1.5}` |
| **3. `pacocoursey/cmdk`** (`cmdk`) | `^1.1.1` | Command Palette (`Ctrl+K`) tìm bài hát/album/thư mục & thao tác audio nhanh |
| **4. `emilkowalski/sonner`** (`sonner`) | `^2.0.8` | Toast thông báo trạng thái tối giản (không dùng `alert()` hay modal chặn thao tác) |
| **5. `emilkowalski/vaul`** (`vaul`) | `^1.1.2` | Drawer trượt mượt cho Audio Output/Upscaling, Signal Path/Spectrogram, EQ/Lyrics/Queue |
| `@tanstack/react-virtual` | `^3.15.4` | Ảo hóa danh sách hàng chục nghìn bài hát, cuộn mượt 60fps |
| `zustand` | `^5.1.0` | State management nhẹ, tách store chống re-render dây chuyền |

---

## 4. Kiến trúc Audio Pipeline & Sơ đồ luồng dữ liệu

### 4.1 Sơ đồ Mermaid tổng thể
```mermaid
flowchart LR
    subgraph IPC["Control / IPC Layer (Tauri + Tokio)"]
        UI["React UI / cmdk / Shortcuts"]
        CMD["Tauri Commands & AudioEngineHandle"]
        EVT["Tauri Events & IPC Channel (FFT 30-60fps)"]
    end

    subgraph DEC["Decoder & DSP Thread (Non-RT, High Priority)"]
        SRC["Disk / File / .cue Virtual Range"]
        SYM["Symphonia + symphonia-opus<br/>(FLAC/WAV/ALAC/AIFF/MP3/OGG/Opus)"]
        DSD["DSD Parser (.dsf/.dff)<br/>DoP v1.1 / FIR DSD->PCM"]
        GAP["Gapless Pre-loader<br/>(Mở sẵn bài tiếp theo trước EOF)"]
        BYP{"Bit-Perfect<br/>Bypass?"}
        DSP["ReplayGain -> 10-Band Biquad EQ<br/>-> rubato Windowed Sinc Resampler<br/>-> TPDF Dither & Bit Quantize"]
    end

    subgraph RB["Lock-Free SPSC Buffers (ringbuf)"]
        AUD_RB["Audio Data RingBuffer<br/>+ Format Boundary Metadata Ring"]
        FFT_RB["Drop-Oldest FFT Tap RingBuffer"]
    end

    subgraph RT["Real-Time Audio Output Thread (MMCSS 'Pro Audio')"]
        WASAPI["WASAPI Exclusive (Event-Driven)<br/>hoặc Shared Fallback<br/>(is_format_supported + auto rate switch)"]
        MON["IMMNotificationClient<br/>(Hot-Unplug Detection)"]
        DAC["USB / Hardware DAC"]
    end

    subgraph ANA["FFT Analyzer Thread"]
        FFT["rustfft 2048-pt Hann<br/>64 Log Bands + Smooth Decay"]
    end

    UI -->|invoke| CMD
    CMD -->|crossbeam-channel| DEC
    SRC --> SYM
    SRC --> DSD
    GAP -.-> SYM
    GAP -.-> DSD
    SYM --> BYP
    DSD --> BYP
    BYP -->|ON: Bit-exact PCM/DoP| AUD_RB
    BYP -->|OFF: f64 pipeline| DSP --> AUD_RB
    AUD_RB -->|lock-free pop, zero alloc| WASAPI
    WASAPI --> DAC
    MON -.->|device-lost| EVT
    DSP -.->|post-DSP stereo tap| FFT_RB
    BYP -.->|read-only tap| FFT_RB
    FFT_RB --> FFT
    FFT -->|Channel binary frames| EVT
    EVT --> UI
```

### 4.2 Sơ đồ ASCII chi tiết các biên giới luồng (Thread Boundaries)
```text
┌───────────────────┐  crossbeam-channel   ┌──────────────────────────────────────────┐
│ Control / IPC     │─────────────────────►│ Decoder & DSP Thread                     │
│ (Tauri Commands)  │                      │  • File I/O + .cue slicing + Gapless     │
└─────────▲─────────┘                      │  • symphonia / symphonia-opus / dsd.rs   │
          │ throttled events               │  • [Bypass=ON]  → bit-exact PCM / DoP    │
          │ + IPC Channel (FFT)            │  • [Bypass=OFF] → RG → EQ → rubato       │
┌─────────┴─────────┐                      │                   → TPDF Dither        │
│ FFT Thread        │                      └────────────────┬────────────────┬────────┘
│  • rustfft 2048pt │                                       │                │
│  • 64 log bins    │ ◄──── ringbuf (drop-oldest) ──────────┘                │
│  • 30–60 fps      │       (read-only tap)                                  ▼
└───────────────────┘                                    ┌────────────────────────────┐
                                                         │ Lock-Free SPSC ringbuf     │
                                                         │ (PCM bytes + TrackBoundary)│
                                                         └────────────────┬───────────┘
                                                                          │ pop() ONLY
                                                                          │ (0 alloc, 0 lock)
                                                         ┌────────────────▼───────────┐
                                                         │ Real-Time Output Thread    │
                                                         │  • MMCSS "Pro Audio"       │
                                                         │  • CoInitializeEx(MTA)     │
                                                         │  • WaitForSingleObject     │
                                                         │  • WASAPI Exclusive/Shared │
                                                         │  • AtomicU64 played_frames │
                                                         └────────────────┬───────────┘
                                                                          ▼
                                                                    [ DAC / Audio ]
```

### 4.3 Quy tắc cứng cho Real-Time Audio Thread (Zero Pop/Click Guarantee)
1. **Cấm tuyệt đối cấp phát bộ nhớ heap** (`Vec::new`, `String`, `Box`, `format!`) trong vòng lặp render sau khi đã khởi tạo stream.
2. **Cấm tuyệt đối khóa `Mutex` / `RwLock`** hay gọi `log!`, `println!`, `emit()` trong callback render.
3. **Chỉ giao tiếp bằng atomic & lock-free SPSC:**
   - Dữ liệu audio đi qua `ringbuf` (pre-allocated theo `sample_rate × channels × bytes_per_sample × buffer_ms`).
   - Tiến độ phát xuất ra qua `AtomicU64` (`played_frames`), cờ tạm dừng/underrun qua `AtomicBool`, volume Shared Mode qua `AtomicU32` (lưu `f32::to_bits()`).
4. **Độ ưu tiên tiến trình:** Luồng output đăng ký Windows MMCSS (`AvSetMmThreadCharacteristicsW("Pro Audio")`) và khởi tạo COM ở chế độ `COINIT_MULTITHREADED`.
5. **Tự động chuyển Sample Rate & Bit Depth (Gapless Transition):**
   - Mỗi đoạn dữ liệu mang theo `TrackBoundary` (chỉ số `generation`, `sample_rate`, `bit_depth`, `channels`, `is_dop`).
   - Khi bài tiếp theo **cùng format**: nối mẫu trực tiếp ngay trong `ringbuf` -> gapless tuyệt đối 0 ms khoảng lặng.
   - Khi bài tiếp theo **khác sample rate / bit depth**: RT thread phát cạn buffer hiện tại, đóng `IAudioClient` sạch sẽ, gọi `is_format_supported` theo thứ tự ưu tiên:
     1. Native exact format (VD: `24-bit` packed hoặc `24-in-32` container đúng sample rate gốc)
     2. `32-bit int` padded (bảo toàn 24-bit LSB không mất bit)
     3. `32-bit float` (nếu DAC yêu cầu)
     4. Hạ về mức sample rate cao nhất DAC hỗ trợ thực tế (nếu Upscaling vượt khả năng DAC) + gửi event cảnh báo `sonner` toast.
6. **Xử lý rút nóng USB DAC (Hot-Unplug Recovery):**
   - Lắng nghe đồng thời lỗi `AUDCLNT_E_DEVICE_INVALIDATED` từ WASAPI và callback `IMMNotificationClient::OnDeviceStateChanged`.
   - Ngay khi phát hiện mất thiết bị: tạm dừng an toàn, giải phóng handle COM mà không `panic!`, giữ nguyên vị trí phát hiện tại, gửi sự kiện `audio://device-lost` -> hiển thị toast *"DAC disconnected — playback paused"*.

### 4.4 Cấu trúc JSON của Signal Path Inspector
```json
{
  "classification": "Enhanced",
  "outputMode": "WasapiExclusive",
  "deviceName": "Topping E50 (USB Audio)",
  "nodes": [
    { "stage": "Source", "label": "FLAC Lossless", "detail": "24-bit / 96 kHz · 2 ch · 3,120 kbps", "status": "bitperfect" },
    { "stage": "Decoder", "label": "Symphonia", "detail": "PCM 32-bit Float (Internal f64)", "status": "bitperfect" },
    { "stage": "Resampler", "label": "Rubato Windowed Sinc", "detail": "2x Integer · Linear Phase · Steep · 192 kHz", "status": "enhanced" },
    { "stage": "Dither", "label": "TPDF Dither", "detail": "Quantized to 24-bit Integer", "status": "enhanced" },
    { "stage": "Output", "label": "WASAPI Exclusive", "detail": "Event-Driven · 24-in-32 / 192 kHz · 20 ms", "status": "bitperfect" },
    { "stage": "Device", "label": "Topping E50", "detail": "Hardware clock active", "status": "bitperfect" }
  ]
}
```
> Khi bật **Off (Bit-Perfect)** và tắt EQ/ReplayGain: `classification` chuyển thành `"BitPerfect"` (chấm xanh lục ngọc `#34D399`), các nút `Resampler`, `EQ`, `ReplayGain`, `Dither` bị bypass hoàn toàn.

---

## 5. Wireframe bố cục 3 vùng & Hệ thống UX/UI

### 5.1 Wireframe Desktop (`1280 × 800` tối ưu, co giãn mượt)
```text
┌────────────────────────┬──────────────────────────────────────────────────────────────────────┐
│ [V] Vesper             │  Albums     Artists     Folders     Playlists     [Search filter...] │
│ ────────────────────── │ ──────────────────────────────────────────────────────────────────── │
│ [ ⌘ Search / Cmd CtrlK]│                                                                      │
│                        │  ┌────────┐  ┌────────┐  ┌────────┐  ┌────────┐  ┌────────┐          │
│ LIBRARY                │  │  Art   │  │  Art   │  │  Art   │  │  Art   │  │  Art   │          │
│  ● Albums              │  │        │  │        │  │        │  │        │  │        │          │
│    Artists             │  └────────┘  └────────┘  └────────┘  └────────┘  └────────┘          │
│    Folders             │  Random Access Memories      Kind of Blue (Remastered)               │
│    Playlists           │  Daft Punk · 24/88.2         Miles Davis · DSD64                     │
│    Favorites           │                                                                      │
│                        │  ─── Track Table (@tanstack/react-virtual, 60fps) ────────────────── │
│ WATCHED FOLDERS        │   #   Title                    Artist        Format           Time   │
│  ▸ D:\Music\HiRes      │   1   Give Life Back to Music  Daft Punk     FLAC · 24/88.2   4:35   │
│  ▸ E:\DSD Archive      │  ▶2   The Game of Love         Daft Punk     FLAC · 24/88.2   5:22   │
│                        │   3   Giorgio by Moroder       Daft Punk     FLAC · 24/88.2   9:04   │
│ [+ Add Folder]         │   4   Within                   Daft Punk     DSF  · DSD64     3:48   │
│                        │                                                                      │
│   ┌────────────────────────────────────────────────────────────────────────────────────────┐  │
│   │ [Art] The Game of Love       [◀◀]  [ ▶ / ❚❚ ]  [▶▶]     [▁▃▅▂▇▄▁]  Vol ────○  [⚙][∿][≡]│  │
│   │       Daft Punk           01:42 ━━━━━━●────────── 05:22                                │  │
│   │       ● BIT-PERFECT 24/88.2                             (Floating Card · #111317)      │  │
│   └────────────────────────────────────────────────────────────────────────────────────────┘  │
└────────────────────────┴──────────────────────────────────────────────────────────────────────┘
```
*Ghi chú trực quan:*
- **Vùng 1 — Sidebar (`220px`, nền `#0A0B0D`, viền phải `#272A30`):** Logo `Vesper` `26px` kèm wordmark tracking nhẹ; pill mở `cmdk` (`Ctrl+K`); điều hướng thư viện; danh sách thư mục đang theo dõi (`notify`).
- **Vùng 2 — Main Library / Album View (`flex-1`):** Header gọn, lưới Album hoặc chi tiết Album hoặc bảng bài hát ảo hóa 60fps (`@tanstack/react-virtual`) với badge định dạng chuẩn `tabular-nums`, hover play, menu chuột phải (`ContextMenu`). Khi chưa có thư mục nhạc: hiển thị **Empty State** với watermark `vesper-mark.svg` mờ tinh tế và nút thêm thư mục.
- **Vùng 3 — Bottom Floating Player Bar:** Card nổi tách nhẹ khỏi đáy & viền (`#111317`, `1px solid rgba(255,255,255,0.08)`, bo góc `12px`, `backdrop-blur`). Gồm:
  - **Trái:** Cover art `44×44`, tên bài/nghệ sĩ, **Signal Path Pill** bấm được (xanh `#34D399` `BIT-PERFECT` / xanh dương `#60A5FA` `ENHANCED`).
  - **Giữa:** Điều khiển phát (`Shuffle`, `Prev`, `Play/Pause`, `Next`, `Repeat`) + Radix `Slider` Seekbar chính xác với accent `#818CF8` và mốc thời gian `tabular-nums`.
  - **Phải:** Mini 24-bar FFT Canvas, Volume Slider (tự động khóa mờ kèm Tooltip giải thích khi WASAPI Exclusive bypass phần cứng), và 3 nút icon (`strokeWidth={1.5}`) mở **3 Drawer `vaul`**.

### 5.2 Hệ thống Overlays (`cmdk`, `sonner`, `vaul`)
1. **`vaul` Drawers** (trượt mượt từ đáy/phải kèm hiệu ứng scale nhẹ nền `shouldScaleBackground`):
   - **Drawer 1 — Audio Output & Upscaling:** Chọn DAC thực tế, công tắc `WASAPI Exclusive (Event-Driven)` / `Shared`, chỉnh Buffer (`10–100 ms`), chọn Upscaling (`Off / 2x / 4x / Fixed 96|192|384 kHz`), chọn Filter (`Linear Phase` / `Minimum Phase`, `Steep` / `Gentle`), cấu hình Dither (`TPDF` / `Off`).
   - **Drawer 2 — Signal Path & Spectrogram Inspector:** Sơ đồ chuỗi xử lý trực tiếp theo từng node màu trạng thái + **Inspect Spectrogram** soi dải tần full-track để kiểm tra nhạc lossless thật vs. upscaled giả (hiển thị cutoff frequency 16kHz/20kHz/22kHz rõ nét).
   - **Drawer 3 — Parametric EQ, Synced Lyrics & Queue:** Tab 1: EQ 10-band biquad với slider dB + Preamp + nhập/xuất file AutoEQ `.txt` + ReplayGain (`Off / Track / Album`). Tab 2: Lời bài hát đồng bộ (`.lrc` hoặc embedded) tự cuộn mượt theo thời gian phát. Tab 3: Hàng chờ phát kéo/chọn bài kế tiếp.
2. **`cmdk` Command Palette (`Ctrl+K`):** Tìm nhanh bài hát, album, nghệ sĩ, thư mục; thực thi trực tiếp lệnh đổi DAC, bật/tắt WASAPI Exclusive, chuyển chế độ Upscaling, chọn preset EQ.
3. **`sonner` Toasts:** Đặt góc dưới phải ngay phía trên Floating Player Bar (VD: *"Vesper · WASAPI Exclusive active (24-bit/192kHz)"*, *"DAC disconnected — playback paused"*, *"Target 384kHz unsupported — using DAC max 192kHz"*, *"Indexed 1,240 tracks"*).

### 5.3 Phím tắt (Keyboard Shortcuts)
| Phím | Hành động |
| :--- | :--- |
| `Space` | Play / Pause |
| `←` / `→` | Tua lùi / tới 5 giây (`Shift + ←/→`: chuyển bài trước / sau) |
| `Ctrl + K` | Mở / đóng Command Palette (`cmdk`) |
| `E` | Bật / tắt nhanh **WASAPI Exclusive Mode** |
| `M` | Mute / Unmute (chỉ áp dụng khi ở WASAPI Shared Mode) |
| `O` | Mở Drawer Audio Output & Upscaling |
| `S` | Mở Drawer Signal Path & Spectrogram |
| `L` / `Q` | Mở Drawer ở tab Lyrics / Queue |

---

## 6. Giao tiếp Tauri v2 IPC & Security Capabilities

### 6.1 Lệnh `invoke` & Kênh dữ liệu (`events` / `Channel`)
| Nhóm | Commands (`invoke`) | Events / Stream |
| :--- | :--- | :--- |
| **Playback** | `play_track(id)`, `play_queue(ids, start)`, `toggle_play()`, `seek(ms)`, `next_track()`, `prev_track()`, `set_volume(db)`, `set_shuffle(bool)`, `set_repeat(mode)` | `player://track-changed`, `player://state-changed`, `player://progress` (throttle ~10Hz) |
| **Audio Engine** | `list_audio_devices()`, `set_output_device(id)`, `set_output_mode(mode)`, `set_buffer_ms(ms)`, `set_upsampling(cfg)`, `get_signal_path()` | `audio://signal-path`, `audio://device-lost`, `audio://notice` (hiển thị `sonner`) |
| **DSP** | `set_dsp_bypass(bool)`, `update_eq(bands, preamp_db)`, `import_autoeq(path)`, `export_autoeq(path)`, `set_replaygain_mode(mode)` | `dsp://updated` |
| **Library** | `add_music_folder(path)`, `remove_music_folder(path)`, `rescan_library()`, `get_albums()`, `get_album_tracks(id)`, `get_artists()`, `get_folder_tree()`, `get_tracks(query)`, `search_library(q)`, `toggle_favorite(id)`, `crud_playlist(...)`, `get_lyrics(track_id)` | `library://scan-progress`, `library://updated` |
| **Analysis** | `subscribe_fft(channel)`, `unsubscribe_fft()`, `inspect_spectrogram(track_id)` | `tauri::ipc::Channel<Vec<u8>>` truyền khung phổ nhị phân 64 bytes @ 30–60fps (overhead thấp hơn `emit` JSON rất nhiều) |

### 6.2 `src-tauri/capabilities/default.json` (Least Privilege)
Chỉ cấp đúng các quyền cần thiết:
- `core:default`, `core:window:allow-minimize`, `core:window:allow-toggle-maximize`, `core:window:allow-close`, `core:window:allow-start-dragging`
- `dialog:allow-open`, `dialog:allow-save` (giới hạn cho chọn thư mục nhạc & file AutoEQ `.txt`)
- `window-state:default`
- `global-shortcut:allow-register`, `global-shortcut:allow-unregister`
- `opener:allow-reveal-item-in-dir`
- **Không** cấp quyền shell tự do (`shell:allow-execute`) hoặc truy cập mạng ngoài không cần thiết.

---

## 7. Lộ trình triển khai 4 Giai đoạn & Tiêu chí nghiệm thu

| Giai đoạn | Phạm vi công việc chính | Tiêu chí nghiệm thu (Verification Gate) |
| :--- | :--- | :--- |
| **Phase 1 — Kiến trúc & Kế hoạch** *(Hiện tại)* | Tạo `IMPLEMENTATION_PLAN.md` cho Vesper, xác minh toolchain, kiểm tra logo gốc `1722×1709`, ghim phiên bản Tauri v2 & 5 repo UI | Người dùng duyệt kế hoạch trước khi viết code |
| **Phase 2 — Rust Audio Core** | Khởi tạo crate audio lõi trong `src-tauri`: decoder (`symphonia` + `symphonia-opus` + `dsd.rs` + `cue.rs`), DSP (`replaygain`, `eq` 10-band, `rubato` Sinc resampler, `dither`, hard bypass), `ringbuf` SPSC lock-free, `wasapi` Exclusive Event-Driven & Shared fallback, `IMMNotificationClient`, `signal_path.rs`, `rustfft` | `cargo test` pass với bộ test: giải mã FLAC 16/44.1 & 24/96 tổng hợp, độ chính xác tần số resampler `rubato` (2x/4x/fixed), parse `.cue` & AutoEQ `.txt`, doP marker `0x05/0xFA`, liệt kê & probe format WASAPI an toàn không panic khi chuyển sample rate |
| **Phase 3 — Giao diện Vesper UI/UX, Branding & Tauri IPC** | Tiền xử lý `assets/vesper-logo-square.png` & chạy `npx tauri icon`; tạo `vesper-mark.svg` & `tray-mono.png`; tích hợp đủ 5 repo (`shadcn/ui`, `lucide-react`, `cmdk`, `sonner`, `vaul`); dựng Library SQLite (`rusqlite` + `lofty` + `notify` + `.lrc`) & kết nối toàn bộ IPC commands/events/Channel | App Tauri build & mở cửa sổ `Vesper` với icon đúng trên taskbar/tray; phát nhạc local thực tế qua Rust engine; đủ 3 `vaul` drawers, `cmdk` `Ctrl+K`, `sonner` toasts, Seekbar & FFT Canvas sống động |
| **Phase 4 — Tối ưu & Kiểm thử** | Kiểm tra rò rỉ bộ nhớ & zero-allocation trên RT loop, profiling re-render React (cô lập Seekbar & FFT Canvas khỏi `@tanstack/react-virtual`), kiểm thử chuyển nóng Exclusive/Shared, đổi upscaling khi đang phát, rút nóng USB DAC | Không crash / không pop-click khi chuyển bài khác sample rate & toggle Exclusive Mode; không rò rỉ bộ nhớ sau stress test; CPU idle & playback thấp, bảng 10,000+ bài cuộn mượt 60fps |

---

> **Bước tiếp theo:** Vui lòng xem xét và xác nhận `IMPLEMENTATION_PLAN.md` này (hoặc nêu các điều chỉnh về crate, layout, hay tính năng nếu cần) để tôi bắt đầu **Phase 2 — Rust Audio Core**.
