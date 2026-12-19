# UPGRADE_PLAN_V2.md — Vesper Next (Local Audiophile Flagship)

> **Phạm vi:** Nâng cấp lớn cho **Vesper** (`d:\Vesper`) từ `v0.1.0` qua 3 mốc phát hành: `v0.2.0` → `v0.3.0` → `v0.4.0`.
> **Trạng thái:** Planning-First — **chờ duyệt trước khi viết bất kỳ dòng code nào của Milestone 1.**
> **Môi trường đã kiểm chứng:** `rustc 1.100.1` · host `x86_64-pc-windows-gnu` · MSYS2 `gcc 13.2.0` · `tauri 2.13` · `windows 0.62.2` · `symphonia 0.6` · `wasapi 0.28` · `rubato 5.1` · `ringbuf 0.6` · `rustfft 6.4` · `lofty 0.26` · `rusqlite 0.44` · `React 19` / `Tailwind CSS v4`.

---

## 1. Tổng quan & Nguyên tắc kiến trúc bất di bất dịch (Invariants)

1. **100% Local Music Player cho Windows:**
   - **KHÔNG** xây dựng network streaming (UPnP/DLNA, RAAT, AirPlay, Chromecast, tích hợp dịch vụ nhạc trực tuyến).
   - **KHÔNG** xây dựng LAN Web Remote / Mobile Remote.
   - Ngoại lệ mạng duy nhất là **2 tính năng opt-in thủ công** do người dùng chủ động kích hoạt:
     - Nút tìm lời `.lrc` theo yêu cầu (`LRCLIB`) và lưu cục bộ cạnh file nhạc (mặc định offline hoàn toàn).
     - Kiểm tra bản cập nhật `tauri-plugin-updater` từ GitHub Releases (`huynguyen020705/vesper`).
2. **Bảo toàn kiến trúc & nhận diện Vesper:**
   - Giữ nguyên **Tauri v2 (`2.13`)**, 100% Rust native audio engine (không HTML5 `<audio>`, không Web Audio API).
   - **Bắt buộc giữ `crate-type = ["rlib"]`** trong `src-tauri/Cargo.toml` để tránh lỗi tràn PE/COFF export ordinal (65,535) của GNU `ld` trên `x86_64-pc-windows-gnu`.
   - **Giữ `[profile.dev] opt-level = 1` và `[profile.dev.package."*"] opt-level = 3`** để DSP/resampler/decoder chạy SIMD tốc độ cao ngay cả ở `tauri dev`.
   - Giữ nguyên hệ màu **matte obsidian**: `#0A0B0D` (nền chính), `#111317` (surface), `#818CF8` (Twilight Indigo accent), `#34D399` (Bit-Perfect), `#60A5FA` (Enhanced), `#FBBF24` (Shared / Clip Warning), `#F87171` (Clip Error).
   - Giữ duy nhất **5 UI repo**: `shadcn/ui` (Radix + Tailwind v4), `lucide-react` (`strokeWidth={1.5}` đồng nhất), `cmdk`, `sonner`, `vaul`.
3. **Real-Time Audio Safety (Zero-Glitch Guarantee):**
   - Trong WASAPI render loop và ASIO `bufferSwitch` / `bufferSwitchTimeInfo` callback: **CẤM** cấp phát bộ nhớ heap (`Vec::push`, `String`, `Box::new`), **CẤM** lock mutex blocking, **CẤM** disk/network I/O.
   - Mọi telemetry (vị trí frame, underrun, clipping count, peak dBFS, trạng thái buffer) trao đổi qua **atomic** (`AtomicU64`, `AtomicU32`, `AtomicBool`) và lock-free SPSC `ringbuf`.
   - Mọi module DSP mới phải tôn trọng công tắc **Hard Bit-Perfect Bypass**.
4. **Không hồi quy (Zero Regression):**
   - Toàn bộ 19 test hiện có (`audio_core_tests.rs`, `library_tests.rs`, `phase4_stress_tests.rs`) phải tiếp tục pass 100%, giữ nguyên chất lượng phát WASAPI Exclusive, Rubato FFT upscaling, Gapless, `.cue`, Now Playing/Fullscreen, Enhanced LRC và thanh cuộn ẩn trong Lyrics.

---

## 2. Bản đồ Milestones & Thiết kế kỹ thuật chi tiết

### Milestone 1 — `v0.2.0` (Audio Core & Windows Polish)

Mục tiêu: Đưa tầng xuất phần cứng & tích hợp Windows lên chuẩn flagship (ASIO Native DSD512, 768 kHz, Memory Play, Exclusive Volume, Headroom/Clip Meter, SMTC, File Associations & Drag-and-Drop).

#### 1.1. ASIO Output & Native DSD64/128/256/512 + PCM 705.6/768 kHz
- **Kiến trúc Pure-Rust COM `IASIO` (`src-tauri/src/audio/output/asio_out.rs`):**
  - Sử dụng trực tiếp crate **`windows 0.62`** đã có sẵn (bổ sung features `Win32_System_Com`, `Win32_System_Registry`).
  - Liệt kê driver ASIO từ Registry `HKLM\SOFTWARE\ASIO\<DriverName>` (đọc `CLSID` & mô tả).
  - Gọi trực tiếp vtable `IASIO` (`#[repr(C)]` theo đúng thứ tự phương thức COM win64): `init`, `getDriverName`, `getDriverVersion`, `getErrorMessage`, `start`, `stop`, `getChannels`, `getLatencies`, `getBufferSize`, `canSampleRate`, `getSampleRate`, `setSampleRate`, `getClockSources`, `setClockSource`, `getSamplePosition`, `getChannelInfo`, `createBuffers`, `disposeBuffers`, `controlPanel`, `future`, `outputReady`.
  - Hỗ trợ `future(kAsioSetIoFormat)` để chuyển phần cứng giữa **PCM** (`kAsioFormatPCM`) và **Native DSD** (`kAsioFormatDSD`).
  - Hỗ trợ các định dạng dây Native DSD phổ biến: `ASIOSTDSDInt8LSB1` (36), `ASIOSTDSDInt8MSB1` (37), `ASIOSTDSDInt8NER8` (40) — xuất trực tiếp **DSD64 / DSD128 / DSD256 / DSD512** không qua DoP, cùng **PCM tới 705.6 kHz / 768 kHz** (`ASIOSTInt32LSB`, `ASIOSTInt24LSB`, `ASIOSTFloat32LSB`, `ASIOSTFloat64LSB`).
  - Tích hợp nút **Open ASIO Control Panel** (`asio_open_control_panel` IPC) gọi `IASIO::controlPanel(hwnd)`.
  - Xử lý thông điệp `asioMessage`: đặc biệt `kAsioResetRequest` / `kAsioResyncRequest` để tự động tái khởi tạo hoặc fallback an toàn khi người dùng đổi buffer trong ASIO panel hoặc rút nóng USB DAC.
- **Lý do KHÔNG dùng `asio-sys` / `ndsd-asio-sys`:**
  - Tránh bắt buộc tải Steinberg ASIO SDK bên ngoài (vấn đề licensing & build reproducibility).
  - Tránh phụ thuộc `bindgen` / `libclang` và ma sát C++ ABI trên toolchain **`x86_64-pc-windows-gnu`**.
  - Kiểm soát hoàn toàn real-time safety (không allocate trong `bufferSwitch`) và dễ test mock bằng `IASIO` stub.
- **Mở rộng WASAPI Exclusive lên 705.6 / 768 kHz (`src-tauri/src/audio/output/wasapi_out.rs`):**
  - Mở rộng `STANDARD_PROBE_RATES`:
    ```rust
    pub const STANDARD_PROBE_RATES: &[u32] = &[
        44_100, 48_000, 88_200, 96_000,
        176_400, 192_000, 352_800, 384_000,
        705_600, 768_000,
    ];
    ```
  - Tự động dò qua `is_supported_exclusive_with_quirks`; không làm chậm khởi động nhờ cache theo device ID và refresh khi có `DevicesChanged`.
- **Trừu tượng hóa `OutputBackend` (`src-tauri/src/audio/output/mod.rs`):**
  - Mở rộng `OutputMode` thành: `WasapiExclusive` | `Asio` | `WasapiShared`.
  - Hỗ trợ **hot-switch** an toàn (drain/stop backend cũ → giải phóng handle/COM → mở backend mới → emit `SignalPathUpdated` mới). Khi ASIO lỗi mở driver hoặc thiết bị bị rút nóng (`AUDCLNT_E_DEVICE_INVALIDATED` / `kAsioResetRequest`), tạm dừng playback và hiển thị toast `sonner`, hỗ trợ fallback về WASAPI Shared khi người dùng chọn.

#### 1.2. Memory Play (RAM Preloading)
- **Module mới:** `src-tauri/src/audio/memory_play.rs`.
- **Cơ chế hoạt động:**
  - Cấu hình `MemoryPlayConfig { enabled: bool, max_budget_mb: u32 }` với các mốc `512` / `1024` (mặc định) / `2048` MB.
  - Khi bật, engine ước lượng dung lượng dữ liệu giải mã (PCM `f64`/`i32` hoặc raw DSD bytes) của bài hiện tại + bài gapless kế tiếp:
    - Nếu nằm trong ngân sách RAM: worker thread giải mã trọn vẹn bài vào `Arc<MemoryTrackBuffer>` (bất biến, căn chỉnh cache-line, release buffer bài cũ ngay khi chuyển bài để không rò rỉ RAM) trước khi đẩy vào `ringbuf` cho output thread — **triệt tiêu 100% disk I/O jitter** khi nghe.
    - Nếu vượt ngân sách (VD: file DSD256/512 dài hoặc SACD ISO lớn): tự động fallback về streaming decoder và gửi thông báo nhẹ qua event `Notice`.
  - Hiển thị trạng thái **`RAM Cached`** (hoặc `RAM Preloading...` / `Streaming Fallback`) ngay trong `SignalPath` (node `Source`/`Memory`).
  - Hỗ trợ pre-load bài kế tiếp ở thread ưu tiên thấp để giữ **Gapless Playback** liền mạch.

#### 1.3. Điều khiển âm lượng cho Exclusive & ASIO Mode
- **Mở rộng `types.rs`:**
  ```rust
  pub enum VolumeMode {
      /// 100% unity gain (0 dB), không chạm tới sample số (mặc định Bit-Perfect).
      FixedFullScale,
      /// Điều khiển volume phần cứng của thiết bị qua Windows IAudioEndpointVolume (UAC2).
      HardwareEndpoint,
      /// 64-bit float gain có làm mượt (de-zipper) + TPDF dither khi < 0 dB.
      Software64BitDithered,
  }
  ```
- **Hardware Endpoint Volume (`src-tauri/src/audio/output/endpoint_volume.rs`):**
  - Dùng `IAudioEndpointVolume` từ `windows 0.62` (`Win32_Media_Audio_Endpoints`) để đặt/đọc `MasterVolumeLevelScalar` và `Mute`. Không thay đổi dữ liệu PCM/DSD gửi tới DAC → **giữ nguyên trạng thái `Bit-Perfect`**. Tự động phát hiện thiết bị không hỗ trợ điều khiển volume phần cứng và báo rõ trên UI.
- **64-bit Float Dithered Software Volume:**
  - Chạy trong `DspPipeline` (hoặc tầng pre-pack của output) dùng gain `f64` có **one-pole ramp smoothing (~10 ms)** để chống pop/click khi kéo thanh trượt, kết hợp TPDF dithering khi lượng tử hóa về 16/24/32-bit integer.
  - **Minh bạch Signal Path:** Ngay khi `volume_db < -0.01 dB` ở chế độ `Software64BitDithered`, `SignalPath` **bắt buộc** chuyển nhãn tổng thể từ `Bit-Perfect` (`#34D399`) sang **`Enhanced (64-bit Volume)`** (`#60A5FA`), kèm node `Volume` ghi rõ mức dB hiện tại. Khi kéo về `0.0 dB` và không có DSP khác hoạt động, tự động khôi phục `Bit-Perfect`.
  - Lưu ý: Với Native DSD / DoP, software volume được khóa (chỉ cho phép `FixedFullScale` hoặc `HardwareEndpoint`) để không làm hỏng bitstream DSD.

#### 1.4. Headroom Management & Real-Time Clipping Indicator
- **Headroom (`dsp.headroom_db: f64`):**
  - Phạm vi `0.0 dB` đến `-6.0 dB` (bước `0.5 dB`).
  - Smart default: khi người dùng bật **EQ / Convolution / Upscaling** lần đầu (nếu đang ở `0 dB`), gợi ý/tự đặt **`-3.0 dB`** để chống méo **Inter-Sample Peaks (ISP)**. Hoàn toàn bypass khi bật **Hard Bit-Perfect Bypass**.
- **Real-Time Peak & Clipping Detector (lock-free):**
  - Trong `SharedTelemetry` bổ sung:
    - `clip_count: AtomicU64` — số lần đỉnh tuyệt đối `|sample| >= 1.0` (hoặc `> 0.9999` sau DSP/volume).
    - `peak_dbfs_bits: AtomicU32` — đỉnh `f32` dBFS gần nhất (giữ peak hold để UI hiển thị rõ ràng).
  - Thêm IPC command `reset_clip_counter`.
  - UI: Hiển thị **Peak dBFS** trong `SignalPath`, và chỉ báo **Clip Warning** tinh tế trên `PlayerBar` + `SignalPath` (chấm/badge `#F87171` kèm số lượng clip, click để reset).

#### 1.5. Windows SMTC (System Media Transport Controls)
- **Module mới:** `src-tauri/src/platform/smtc.rs` (compile `#[cfg(target_os = "windows")]`).
- Dùng trực tiếp WinRT projections từ **`windows 0.62`** (features: `Media`, `Media_Control`, `Storage`, `Storage_Streams`, `Win32_System_WinRT`, `Win32_Foundation`), bind vào HWND của cửa sổ chính Tauri qua `ISystemMediaTransportControlsInterop`.
- Đồng bộ tức thì: `PlaybackStatus` (Playing/Paused/Stopped), `Title`, `Artist`, `AlbumTitle`, `Thumbnail` (từ `cover_path` qua `RandomAccessStreamReference::CreateFromFile`), và `TimelineProperties` (cập nhật theo seek / track change).
- Nhận sự kiện phím media vật lý, tai nghe Bluetooth, và flyout media của Windows 11 (`Play`, `Pause`, `Next`, `Previous`, `Stop`) chuyển thẳng vào `AudioEngine` / `PlayQueue`.

#### 1.6. File Associations, Open With & Drag-and-Drop
- **`src-tauri/tauri.conf.json`:** Đăng ký `bundle.fileAssociations` cho:
  - Lossless/PCM: `.flac`, `.wav`, `.alac`, `.aiff`, `.wv`
  - DSD/Disc: `.dsf`, `.dff`, `.iso`, `.cue`
  - Lossy: `.mp3`, `.ogg`, `.opus`
- **Startup & Single-Instance routing (`src-tauri/src/lib.rs`):**
  - Đọc đường dẫn file hợp lệ từ `std::env::args()` khi khởi động lạnh và từ callback của `tauri-plugin-single-instance` khi click đúp file trong Windows Explorer lúc Vesper đang mở → emit event `app://open-files` hoặc phát trực tiếp vào `PlayQueue`.
- **Drag-and-Drop (`src/App.tsx`):**
  - Lắng nghe Tauri v2 `getCurrentWebview().onDragDropEvent`:
    - Kéo-thả **file nhạc**: tạo queue tạm và phát ngay (kèm overlay obsidian viền Indigo tinh tế khi hover).
    - Kéo-thả **thư mục**: hỏi/thêm nhanh vào Watched Folders và kích hoạt quét nền.

---

### Milestone 2 — `v0.3.0` (Studio DSP & Local Formats)

Mục tiêu: Đưa bộ xử lý âm thanh số lên chuẩn phòng thu và mở rộng hỗ trợ định dạng audiophile cục bộ (WavPack DSD, SACD ISO).

#### 2.1. Nâng cấp DSD-to-PCM Decimator đa tầng (`src-tauri/src/audio/decoder/dsd/`)
- Tách `src-tauri/src/audio/decoder/dsd.rs` thành module gọn: `dsd/mod.rs` (parser DSF/DFF + DoP v1.1) và `dsd/decimator.rs` (bộ lọc đa tầng mới).
- **Cấu trúc 3 tầng cascaded polyphase / half-band FIR (`f64`):**
  - **Stage 1 (8× Byte-LUT Polyphase FIR):** Xử lý trực tiếp từng byte DSD (8 bit/lần) bằng bảng tra 256 phần tử tính trước cho mỗi phase — giảm ~8× phép nhân, đạt suy hao nhiễu siêu âm (>100 kHz) **>120 dB**.
  - **Stage 2 (Half-Band Decimation):** Chuỗi tầng half-band 2× (các hệ số chẵn = 0 tối ưu SIMD/CPU) đưa tốc độ từ `dsd_rate / 8` xuống `2×` sample rate đích.
  - **Stage 3 (Selectable Final Low-Pass 2× FIR):** Người dùng chọn tần số cắt **`24 kHz`** (siêu sạch cho DSD64/loa bookshelf), **`30 kHz`** (mặc định cân bằng), hoặc **`50 kHz`** (băng rộng cho DAC/tai nghe Hi-Res).
- **Tùy chọn mới trong `DspConfig`:**
  - `dsd_pcm_target_rate: u32` (`88_200` / `176_400` / `352_800` Hz — tự clamp theo khả năng DAC).
  - `dsd_lowpass_hz: u32` (`24_000` / `30_000` / `50_000` Hz).
  - `dsd_gain_db: f64` (`0.0` hoặc `+6.0` dB — bù chuẩn mức tham chiếu SACD 50% modulation).

#### 2.2. PCM → DSD Sigma-Delta Modulator (`src-tauri/src/audio/dsp/dsd_modulator.rs`)
- **Đường dẫn xử lý:** PCM (`f64`) → `rubato::Fft<f64>` upsample tới đúng tốc độ bit DSD (`64×` / `128×` / `256×` theo họ 44.1 kHz hoặc 48 kHz) → **7th-order CRFB Sigma-Delta Modulator (`f64`)** (hoặc 5th-order tùy chọn nhẹ CPU) có bộ giới hạn trạng thái chống quá tải (anti-overload state clamp, tự reset nhẹ nếu phát hiện mất ổn định).
- **Đầu ra:**
  - Nếu backend là **ASIO Native DSD**: đóng gói trực tiếp theo `ASIOSTDSDInt8LSB1`/`MSB1`/`NER8` (hỗ trợ DSD64/128/256).
  - Nếu backend là **WASAPI Exclusive**: đóng gói **DoP v1.1** (`0x05`/`0xFA` — kiểm tra tốc độ DoP tương ứng `176.4 / 352.8 / 705.6 kHz` qua `is_format_supported`).
- Mặc định **Tắt**; tự động hiển thị cảnh báo/tắt an toàn nếu thiết bị hiện tại không hỗ trợ DSD/DoP.

#### 2.3. Partitioned FFT Overlap-Save Convolution Engine (`src-tauri/src/audio/dsp/convolution.rs`)
- Triển khai **Uniformly Partitioned FFT Overlap-Save Convolution (`f64`)** dựa trên crate `rustfft 6.4` đã có sẵn (không thêm dependency FFT mới).
- Đọc file Impulse Response `.wav` bằng crate **`hound 3.5`** (hỗ trợ 16/24/32-bit int & 32-bit float):
  - **Mono IR** (1 ch): áp dụng giống nhau cho L/R.
  - **Stereo IR** (2 ch): xử lý độc lập L→L, R→R.
  - **True-Stereo IR** (4 ch: `LL, LR, RL, RR` từ REW, Acourate, AutoEQ Convolution): ma trận 2×2 đầy đủ cho không gian phòng/tai nghe chính xác.
- **Tự động resample IR** bằng `rubato::Fft<f64>` khi `ir_sample_rate != active_sample_rate` (chạy trên decoder/config thread, tuyệt đối không chạy trong audio callback).
- Kích thước partition tối ưu (`4096` hoặc `8192` mẫu — cân bằng CPU & độ trễ), tiền cấp phát toàn bộ buffer FFT/overlap trước khi phát.
- Hỗ trợ công tắc bật/tắt, gain bù tự động/tùy chỉnh (`ir_gain_db`), và chỉ báo trong `SignalPath`.

#### 2.4. Headphone Crossfeed — BS2B (`src-tauri/src/audio/dsp/crossfeed.rs`)
- Bộ lọc **Bauer Stereophonic-to-Binaural (BS2B)** viết pure-Rust `f64` (2 bộ lọc bậc 1 cho low-pass crossfeed và high-shelf boost bù đáp tần, tính hệ số chính xác theo `sample_rate`).
- Các preset chuẩn:
  - `Off`
  - `Default` (`700 Hz` / `4.5 dB`)
  - `ChuMoy` (`700 Hz` / `6.0 dB`)
  - `JanMeier` (`650 Hz` / `9.5 dB`)
  - `Custom { fcut_hz: 300..=2000, feed_db: 1.0..=15.0 }`
- Chạy sau Convolution/EQ và trước Resampler/Volume; bỏ qua hoàn toàn khi Hard Bit-Perfect Bypass bật.

#### 2.5. Mở rộng định dạng nhạc Local: WavPack (`.wv`) & SACD ISO (`.iso`)
- **WavPack (`.wv` + WavPack DSD) — `src-tauri/src/audio/decoder/wavpack_dec.rs`:**
  - Dùng crate **`wavpack = "0.4"`** (license **BSD-3-Clause**, wrap `libwavpack` C chính thức, biên dịch qua `cc` bằng MSYS2 `gcc 13.2.0` đã xác minh trên máy).
  - Hỗ trợ đầy đủ: PCM lossless 16/24/32-bit int, 32-bit float, hybrid (`.wv` + `.wvc`), đa kênh, **và WavPack 5 DSD** (chuyển sang Native DSD/DoP hoặc Multi-stage DSD-to-PCM).
  - *Lý do loại trừ các lựa chọn khác:*
    - `symphonia-codec-wavpack`: license **GPL-3.0-or-later** (xung đột license MIT của Vesper).
    - `wavicle`: license MPL-2.0 và chỉ hỗ trợ PCM mono/stereo, **không có DSD**.
- **SACD ISO (`.iso`) — `src-tauri/src/audio/decoder/sacd/`:**
  - Cấu trúc module: `sacd/mod.rs` (sector reader + TOC parser), `sacd/dst.rs` (pure-Rust DST lossless decoder), `sacd/downmix.rs` (ITU-R BS.775 downmix cho đa kênh 5.0/5.1 về stereo an toàn khi DAC chỉ có 2 kênh).
  - Hỗ trợ cả **2048-byte** (ISO chuẩn) và **2064-byte** (raw sector có header/EDC) sectors.
  - Đọc `SACDMTOC` tại LSN 510, phân tích `SACDTwoCh` (Stereo Area) và `SACDMulCh` (Multichannel Area), `SACDTRL1`/`SACDTRL2` (danh sách track/offset/thời lượng), `SACDTTxt` (metadata title/artist/album/composer).
  - Giải mã frame DSD không nén trực tiếp và **DST (Direct Stream Transfer)** lossless thuần Rust.
  - Đưa các track trong `.iso` vào thư viện SQLite dạng **track ảo** (tương tự `.cue`, lưu `iso_area`, `iso_track_index`, `iso_start_lsn`, `iso_end_lsn`) với tùy chọn ưu tiên Stereo/Multichannel area.
  - Lưu ý kiểm thử: Xây dựng fixture `.iso` tổng hợp tối thiểu (mock `SACDMTOC` + 2Ch Area TOC + frame DSD thật) để test parser & seek tự động trong CI/unit test mà không phụ thuộc file bản quyền lớn.

---

### Milestone 3 — `v0.4.0` (Audiophile Library & Tools)

Mục tiêu: Hoàn thiện quản lý kho nhạc audiophile chuyên sâu, công cụ metadata/phân tích cục bộ, và đánh giá kỹ VST3 hosting.

#### 3.1. Background Loudness & Dynamic Range Scanner (EBU R128 + DR Meter)
- **Module mới:** `src-tauri/src/library/analysis_worker.rs`.
- Dùng crate **`ebur128 = "0.1.11"`** (MIT, pure Rust, bật feature `precision-true-peak`) để tính:
  - Integrated loudness (**LUFS**), chuyển đổi sang **ReplayGain 2.0** (`-18.0 - lufs` dB) cho cả **Track** và **Album**.
  - **True Peak (dBTP)** (4× oversampled peak).
- Tự triển khai thuật toán **TT Dynamic Range (`DR`) Meter** (block 3s RMS, top 20% RMS mean trừ peak dBFS, làm tròn chuẩn DR integer `DR1`–`DR20+`) — cho cả từng track và điểm `DR` trung bình album.
- Chạy ở thread nền ưu tiên thấp, hỗ trợ **Start / Pause / Cancel**, tiến độ gửi qua event `library://analysis-progress`, chỉ quét các track/album chưa có kết quả (hoặc khi người dùng bấm "Re-analyze").
- Ghi vào SQLite (`replay_gain_track_db`, `replay_gain_album_db`, `true_peak_dbtp`, `dr_score`, `album_dr_score`) — không tự sửa file nhạc gốc của người dùng.
- Hiển thị badge tinh tế **`DR12`** (màu phân cấp kín đáo: `#34D399` cho DR≥10, `#8A8F98` trung tính cho DR 7–9, `#FBBF24` cho DR≤6) ngay cạnh badge định dạng trong TrackList, AlbumDetail và NowPlayingView.

#### 3.2. Built-in Tag & Cover Art Editor
- Sử dụng trực tiếp API ghi tag của **`lofty 0.26`** (đã có trong `Cargo.toml`) để sửa an toàn:
  - `Title`, `Artist`, `Album Artist`, `Album`, `Composer`, `Year`, `Genre`, `Track #`, `Disc #`, `Embedded Lyrics`.
  - Thay đổi / nhúng / xóa ảnh bìa album (`FrontCover` picture frame, tự resize tùy chọn khi >2000 px hoặc giữ nguyên gốc).
- **Ghi an toàn (Safe Write):** Kiểm tra file không bị khóa (nếu chính file đó đang phát, hiển thị cảnh báo hoặc re-open sạch sau khi ghi), đồng bộ ngay vào SQLite + cache cover mới + cập nhật UI & SMTC.
- **Bảo vệ track ảo:** Vô hiệu hóa chỉnh sửa ghi trực tiếp đối với virtual track của `.cue` và `.iso` (hiển thị chú thích read-only rõ ràng).

#### 3.3. Tổ chức kho nhạc nâng cao
1. **Multi-Version Album Grouping:**
   - Tính khóa chuẩn hóa `canonical_album_key = normalize(album_artist) + "::" + normalize(strip_edition_suffix(album))` (loại bỏ hậu tố phổ biến như `[Remaster]`, `(24/96)`, `(DSD64)`, `(Deluxe)`, `(SACD)` chỉ dùng cho gom nhóm hiển thị — KHÔNG sửa tag gốc).
   - Cho phép bật/tắt chế độ nhóm trong view **Albums**; khi vào trang Album có dãy pill chuyển nhanh giữa các phiên bản (VD: `FLAC 16/44` · `FLAC 24/96 Remaster` · `DSD64` · `SACD ISO`), kèm badge `DR` tương ứng của từng bản để so sánh trực tiếp.
2. **Focus Filters & Smart Playlists:**
   - Engine truy vấn lọc tổ hợp ở SQLite backend (`query_tracks_filtered`), hỗ trợ điều kiện:
     - `codecs[]`, `min_bit_depth` / `max_bit_depth`, `min_sample_rate` / `max_sample_rate`, `min_dr` / `max_dr`, `min_year` / `max_year`, `genres[]`, `is_favorite`, `min_play_count`, `only_dsd`, `only_hires`.
   - Lưu quy tắc lọc dạng JSON vào bảng `smart_playlists` để danh sách tự cập nhật mỗi khi thư viện thay đổi.
3. **PDF Booklet Viewer:**
   - Khi quét hoặc mở Album Detail, tự phát hiện các file `.pdf` nằm trong thư mục album (hoặc thư mục con `Booklet/`, `Scans/`).
   - Hiển thị nút **`Booklet`** trong header trang Album: mở nhanh bằng trình đọc PDF mặc định của Windows qua **`tauri-plugin-opener`** (thêm permission `opener:allow-open-path` trong `capabilities/default.json`) — không kéo bundle PDF.js nặng vào app; đồng thời cung cấp tùy chọn xem nhúng lightweight qua WebView2 native PDF viewer nếu người dùng mở trong tab phụ.
4. **Playlist `.m3u` / `.m3u8` Import & Export:**
   - Parser/writer UTF-8 M3U8 (`#EXTM3U`, `#EXTINF:duration,Artist - Title`) trong `src-tauri/src/library/m3u.rs`.
   - Hỗ trợ giải đường dẫn tương đối & tuyệt đối khi import; đối chiếu với SQLite `tracks` (tự động báo số track khớp / không tìm thấy qua toast `sonner`).
5. **Local Play History & Listening Stats:**
   - Ghi nhận vào bảng `play_history` khi track được phát ≥ 30 giây hoặc ≥ 50% thời lượng (100% lưu cục bộ SQLite, tuyệt đối không gửi telemetry ra ngoài).
   - Tăng `play_count` và cập nhật `last_played_at`; hiển thị view **History / Stats** nhỏ gọn (Top Artists, Top Albums, tổng thời lượng nghe theo codec/Hi-Res, lịch sử phát gần đây).
6. **On-Demand Local Lyrics Fetcher (Tùy chọn thủ công):**
   - Nút **`Fetch Lyrics`** trong `NowPlayingView` (chỉ xuất hiện khi track chưa có lyrics cục bộ hoặc trong menu ngữ cảnh).
   - Khi người dùng chủ động bấm, gọi `https://lrclib.net/api/get` qua **`ureq = { version = "3.6", default-features = false, features = ["native-tls", "gzip", "json"] }`** (dùng Windows Schannel native TLS, biên dịch sạch trên MinGW không cần OpenSSL/NASM).
   - Cho phép xem trước hoặc lưu thẳng thành file `.lrc` UTF-8 ngay cạnh file nhạc gốc để lần sau đọc 100% offline. Mặc định **KHÔNG BAO GIỜ** tự gọi mạng.

#### 3.4. Auto-Updater (Opt-In)
- Tích hợp **`tauri-plugin-updater = { version = "2.14", default-features = false, features = ["native-tls", "zip"] }`** + **`@tauri-apps/plugin-updater@^2.14.1`**.
- Kiểm tra file `latest.json` trên GitHub Releases (`https://github.com/huynguyen020705/vesper/releases/latest/download/latest.json`) với xác minh chữ ký **Ed25519** (`pubkey` đặt trong `tauri.conf.json`).
- **Cơ chế Opt-in:** Có nút **"Check for Updates"** trong hộp thoại About / Settings và công tắc tùy chọn kiểm tra thụ động khi khởi động (mặc định tắt hoặc chỉ thông báo nhẹ qua toast `sonner` không gây gián đoạn, tuyệt đối không tự cài đặt ngầm).

#### 3.5. Đánh giá tính khả thi kỹ thuật VST3 Plugin Hosting
- **Môi trường `x86_64-pc-windows-gnu`:**
  - Về mặt nhị phân, gọi COM vtable của VST3 trên Windows x64 (`extern "system"`) khả thi tương đương `IASIO`.
  - **Tuy nhiên**, rủi ro thực tế **RẤT CAO** khi host plugin `.vst3` **in-process**:
    1. Plugin thương mại (.vst3) được biên dịch bằng MSVC với C++ exceptions / CRT riêng và thường giả định kiến trúc DAW lớn; lỗi segfault/UB trong 1 plugin sẽ **làm sập ngay tiến trình Vesper** và gây nổ/treo ở WASAPI Exclusive.
    2. Giao diện plugin (`IPlugView::attached` với HWND con) xung đột focus/DPI/z-order với cửa sổ WebView2 frameless/fullscreen.
    3. Kéo theo chi phí bảo trì ABI VST3 lớn (preset `.vstpreset`, parameter automation, latency compensation, thread-safety quirks).
- **Quyết định kiến trúc khuyến nghị:**
  - **KHÔNG** nhúng VST3 in-process trong `v0.2.0`–`v0.4.0` để bảo vệ tuyệt đối độ ổn định bit-perfect của Vesper.
  - Nếu triển khai ở lộ trình **post-`v0.4.0`**, tách thành binary độc lập **`vesper-vst-host.exe` (Out-of-Process Sandboxed Sidecar)** giao tiếp qua shared-memory SPSC ring buffer + watchdog tự động bypass sang dry signal trong <20 ms nếu sidecar treo hoặc crash.

---

## 3. Danh sách Crates Rust & Packages NPM mới

*(Tất cả đã kiểm chứng tương thích `rustc 1.100.1`, `x86_64-pc-windows-gnu`, MSYS2 `gcc 13.2.0`, `tauri 2.13` và tương thích license MIT.)*

| Thư viện | Phiên bản / Features | Milestone | License | Ghi chú MinGW / Kỹ thuật |
| --- | --- | --- | --- | --- |
| `windows` *(đã có)* | `0.62` — thêm features: `Win32_System_Com`, `Win32_System_Registry`, `Win32_Media_Audio_Endpoints`, `Win32_System_WinRT`, `Media`, `Media_Control`, `Storage`, `Storage_Streams` | M1 | MIT/Apache-2.0 | Tái sử dụng đúng crate có sẵn trong `Cargo.lock`, không sinh version trùng lặp |
| `hound` | `3.5` | M2 | Apache-2.0 | Đọc file Impulse Response `.wav` (int/float, 1/2/4 ch); pure Rust |
| `wavpack` | `0.4` | M2 | BSD-3-Clause | Wrap `libwavpack` C qua `cc` + `gcc 13.2.0`, hỗ trợ PCM/float/hybrid/**DSD** |
| `ebur128` | `0.1.11` (`precision-true-peak`) | M3 | MIT | Pure Rust, đo ITU-R BS.1770 / EBU R128 LUFS & True Peak |
| `ureq` | `3.6` (`default-features = false`, `["native-tls", "gzip", "json"]`) | M3 | MIT/Apache-2.0 | Dùng Windows Schannel (`native-tls`), tránh `aws-lc-rs`/NASM trên MinGW |
| `tauri-plugin-updater` | `2.14` (`default-features = false`, `["native-tls", "zip"]`) | M3 | MIT/Apache-2.0 | Pin nhánh `2.x` khớp `tauri 2.13` (**KHÔNG** dùng `3.0.0-alpha.*`) |
| `@tauri-apps/plugin-updater` | `^2.14.1` | M3 | MIT/Apache-2.0 | Package NPM đồng bộ `tauri-plugin-updater 2.14` |

**Các crate chủ động KHÔNG dùng:**
- `asio-sys` / `ndsd-asio-sys`: đòi Steinberg SDK ngoài + `bindgen`/`libclang` + ma sát C++ ABI trên MinGW.
- `symphonia-codec-wavpack`: license `GPL-3.0-or-later` (xung đột MIT).
- `wavicle`: không hỗ trợ WavPack DSD.
- `ureq`/`tauri-plugin-updater` default `rustls` (`aws-lc-rs`): nặng và dễ lỗi assembler/CMake trên `x86_64-pc-windows-gnu`.

**Cập nhật `src-tauri/capabilities/default.json`:**
- M1: giữ nguyên quyền tối thiểu; drag-and-drop & SMTC chạy ở Rust/webview native không cần quyền nguy hiểm.
- M3: bổ sung `opener:allow-open-path` (mở PDF booklet) và `updater:default` (opt-in check/install).

---

## 4. Kế hoạch Migration Schema SQLite (Tương thích ngược, Zero Data Loss)

Áp dụng cơ chế **`PRAGMA user_version`** trong `src-tauri/src/library/db.rs`:
- Trước khi nâng version bất kỳ (`old_ver < TARGET_VER`), tự động copy file DB sang `library.sqlite.bak-v{old_ver}` (chỉ khi là file trên đĩa, bỏ qua `:memory:`).
- Toàn bộ từng bước migration chạy trong một **transaction nguyên tử (`BEGIN ... COMMIT`)**; lỗi sẽ rollback giữ nguyên DB cũ.

### `v0 → v1` (Milestone 1 — giữ tương thích nền)
- Không đổi cấu trúc bảng `tracks` bắt buộc; chuẩn hóa đặt `PRAGMA user_version = 1` cho DB `v0.1.0` hiện có.

### `v1 → v2` (Milestone 2 — SACD ISO virtual tracks)
- Tạo lại bảng `tracks` (khi cần mở rộng ràng buộc `UNIQUE` để chứa cả `.cue` và `.iso` mà không đụng độ `cue_start_frame = NULL`), giữ toàn bộ cột và dữ liệu cũ (`is_favorite`, `replay_gain_*`, `cover_path`):
  - Cột mới trên `tracks`:
    - `iso_area TEXT` (`'stereo'` | `'multichannel'` | `NULL`)
    - `iso_track_index INTEGER` (`NULL` cho file thường / `.cue`)
    - `iso_start_lsn INTEGER`
    - `iso_end_lsn INTEGER`
  - Ràng buộc mới: `UNIQUE(path, cue_start_frame, iso_area, iso_track_index)` *(lưu ý SQLite coi `NULL` khác nhau trong UNIQUE index — dùng `COALESCE` hoặc unique index biểu thức `CREATE UNIQUE INDEX idx_tracks_unique_key ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1))` để chống trùng tuyệt đối!).*

### `v2 → v3` (Milestone 3 — EBU R128, DR, Metadata mở rộng, Multi-Version, Stats, Smart Playlists)
```sql
-- 1. Mở rộng bảng tracks
ALTER TABLE tracks ADD COLUMN composer TEXT;
ALTER TABLE tracks ADD COLUMN true_peak_dbtp REAL;
ALTER TABLE tracks ADD COLUMN dr_score INTEGER;
ALTER TABLE tracks ADD COLUMN album_dr_score INTEGER;
ALTER TABLE tracks ADD COLUMN analyzed_at INTEGER;
ALTER TABLE tracks ADD COLUMN canonical_album_key TEXT;
ALTER TABLE tracks ADD COLUMN edition_label TEXT;
ALTER TABLE tracks ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tracks ADD COLUMN last_played_at INTEGER;
ALTER TABLE tracks ADD COLUMN booklet_path TEXT;

CREATE INDEX IF NOT EXISTS idx_tracks_canonical_album ON tracks(canonical_album_key);
CREATE INDEX IF NOT EXISTS idx_tracks_dr ON tracks(dr_score);
CREATE INDEX IF NOT EXISTS idx_tracks_play_count ON tracks(play_count);

-- 2. Lịch sử phát nhạc cục bộ
CREATE TABLE IF NOT EXISTS play_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id INTEGER NOT NULL,
    played_at INTEGER NOT NULL,
    duration_played_ms INTEGER NOT NULL,
    FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at DESC);

-- 3. Smart Playlists (lưu rule Focus Filter dưới dạng JSON)
CREATE TABLE IF NOT EXISTS smart_playlists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    rules_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

PRAGMA user_version = 3;
```

---

## 5. Kiến trúc UI/UX (Giữ tối giản, không rối giao diện)

Tất cả tính năng mới gắn gọn vào hệ thống `vaul` drawer & views hiện có, dùng đúng 5 UI repo và bảng màu obsidian:

| Khu vực / Component | Tính năng mới được tích hợp | Ghi chú thiết kế |
| --- | --- | --- |
| **`AudioOutputDrawer.tsx`** (`vaul`) | Chuyển đổi 3 chế độ **WASAPI Exclusive / ASIO / WASAPI Shared**; nút **ASIO Control Panel**; **Memory Play** toggle + chọn budget (`512 MB / 1 GB / 2 GB`); **Volume Mode** (`Fixed 0 dB` / `Hardware` / `64-bit Dithered`); **DSD Output & Decimator** (`DoP`, `Native DSD`, `PCM 88.2/176.4/352.8 kHz`, Low-pass `24/30/50 kHz`, Gain `+0/+6 dB`); **PCM→DSD** toggle (DSD64/128/256) | Chia 2 tab gọn: **Output & Memory** và **Upscaling & DSD** để chiều cao drawer không vượt `72vh` |
| **`EqDrawer.tsx`** → **DSP Studio Drawer** (`vaul`) | Giữ **Hard Bit-Perfect Bypass** ở đầu drawer; chia 3 tab: **EQ & ReplayGain** (10-band + AutoEQ + **Headroom `0` to `-6 dB`**), **Convolution** (nạp/xóa IR `.wav`, hiển thị số kênh mono/stereo/true-stereo, gain bù, toggle), **Crossfeed** (BS2B presets + sliders custom) | Giữ nguyên shortcut `G` |
| **`SignalPathSpectrogramDrawer.tsx`** (`vaul`) | Thêm node **`RAM Cached`**, **`Headroom`**, **`Convolution`**, **`BS2B Crossfeed`**, **`64-bit Volume`**, **`PCM→DSD`**, **`Clip / Peak dBFS`** (kèm nút **Reset Clip**) | Cập nhật nhãn `Enhanced (64-bit Volume)` chính xác theo trạng thái thực |
| **`PlayerBar.tsx`** | Volume slider tự mở khóa khi chọn `HardwareEndpoint` hoặc `Software64BitDithered` (khóa khi `FixedFullScale` / DSD); badge **`CLIP`** nhỏ gọn màu `#F87171` (chỉ hiện khi `clip_count > 0`, click để reset) | Không thêm nút rác làm chật Player Bar |
| **`NowPlayingView.tsx`** | Nút thủ công **`Fetch Lyrics`** (chỉ hiện khi bài chưa có `.lrc` cục bộ, kèm tùy chọn lưu `.lrc` cạnh file nhạc); hiển thị badge **`DR12`** cạnh badge định dạng | Giữ vẻ đẹp tĩnh lặng, không thanh cuộn lyrics |
| **Sidebar + `MainView.tsx`** | Thêm mục **`History`** (stats & lịch sử nghe cục bộ); nút **`Focus Filter`** (popover/bar lọc tổ hợp + Save as Smart Playlist) trên `All Tracks` / `Albums`; nút **Import / Export `.m3u8`** trong view `Playlists` | Dùng icon `lucide-react` `strokeWidth={1.5}` |
| **Album Detail View** | Dãy pill chuyển **Multi-Version Editions** (16/44, 24/96, DSD64, SACD ISO); badge `DR` album; nút **`Booklet`** (nếu có `.pdf` trong thư mục); nút **Analyze DR/RG** | Gọn trong header hiện tại |
| **`TagEditorDrawer.tsx`** (`vaul` mới, mở qua ContextMenu) | Sửa metadata, embedded lyrics và thay ảnh bìa album bằng `lofty` (chỉ hiện khi chuột phải vào track/album → *Edit Tags & Art*) | Không chiếm diện tích màn hình chính |
| **About / Settings Dialog** | Tiến độ **Background EBU R128 / DR Scanner** (Pause/Resume/Rescan) và nút **Check for Updates** (opt-in `sonner` toast) | Không thêm tab Settings cồng kềnh |
| **`CommandPalette.tsx`** (`Ctrl+K`) | Bổ sung lệnh nhanh: chuyển ASIO/WASAPI, bật/tắt Memory Play, preset BS2B, Reset Clip Counter, Focus Filter presets, Check for Updates | Tìm kiếm bàn phím 100% |

---

## 6. Chiến lược Unit Test, Integration Test & Stress Test

Cổng kiểm soát bắt buộc cuối **mỗi Milestone**:
1. `cargo clippy --all-targets -- -D warnings` (0 lỗi, 0 warning)
2. `cargo test -- --nocapture` (pass 100%, giữ khóa `HARDWARE_LOCK` cho test phần cứng)
3. `npx tsc --noEmit && npm run build` (0 lỗi, 0 chunk warning)

### Test theo từng Milestone
- **Milestone 1 (`v0.2.0`):**
  - `asio_vtable_and_enumeration_smoke`: Xác nhận layout struct `IASIO` vtable, enumerate registry an toàn kể cả khi máy không cài ASIO driver (trả danh sách rỗng, không panic).
  - `memory_play_budget_and_fallback`: Kiểm tra load bài dưới budget trả `RAM Cached`, bài vượt budget tự fallback streaming, không tăng bộ nhớ sau 20 lần đổi bài liên tiếp.
  - `volume_64bit_dezipper_and_signal_path`: Kiểm tra ramp smoothing không sinh step discontinuity, `volume < 0 dB` chuyển `SignalPath` sang `Enhanced (64-bit Volume)`, `0 dB` giữ `Bit-Perfect`.
  - `headroom_and_clip_detector`: Đưa sóng sine `+1.5 dBFS` qua pipeline → `clip_count > 0` & `peak_dbfs > 0`; bật `headroom_db = -3.0` → `clip_count == 0`; `reset_clip_counter` đưa về `0`.
  - `wasapi_768khz_probe_non_fatal`: Xác nhận probe `705_600`/`768_000` chạy sạch trên cả phần cứng chỉ hỗ trợ 192/384 kHz.
  - `smtc_and_drag_drop_arg_parsing`: Test parser CLI/drag-drop lọc đúng đuôi hỗ trợ và bỏ qua file rác.
- **Milestone 2 (`v0.3.0`):**
  - `dsd_multistage_ultrasonic_attenuation`: Chạy tín hiệu DSD64 tổng hợp (1 kHz + nhiễu định hình siêu âm) qua 3 tầng decimator → kiểm chứng suy hao nhiễu >100 kHz đạt chuẩn và mức đáp ứng cho cả 3 cutoff `24 / 30 / 50 kHz`, gain `+0 / +6 dB`.
  - `pcm_to_dsd_modulator_stability`: Đưa sine `0 dBFS` & `-6 dBFS` vào Sigma-Delta modulator trong 10 giây → không NaN/Inf, không kẹt bão hòa (state clamp hoạt động).
  - `convolution_fft_impulse_identity_and_true_stereo`: Dirac delta `.wav` IR trả tín hiệu gốc chính xác (sai số `< 1e-10`), test đủ mono/stereo/4-ch true-stereo và tự resample khi IR `48 kHz` phát trên stream `96 kHz`.
  - `bs2b_crossfeed_presets_and_bypass`: Kiểm tra attenuation L→R ở 100 Hz / 5 kHz đúng lý thuyết preset và bypass bit-exact khi `Off` / Hard Bypass.
  - `wavpack_pcm_and_dsd_decode`: Giải mã file `.wv` PCM và WavPack DSD fixture (kiểm tra seek & EOF sạch).
  - `sacd_iso_mtoc_parser_and_downmix`: Fixture ISO tối thiểu kiểm chứng đọc `SACDMTOC`, tách track ảo, đọc `2048`/`2064`-byte sectors, và kiểm chứng ma trận ITU-R BS.775 downmix không clipping.
- **Milestone 3 (`v0.4.0`):**
  - `sqlite_migrations_v0_to_v3_preserve_data`: Nạp fixture DB đúng schema `v0.1.0` (có `is_favorite = 1`, playlist, replay gain) → migrate lên `v3` → verify toàn bộ dữ liệu cũ nguyên vẹn và có file backup `.bak-v0`.
  - `ebur128_and_dr_meter_accuracy`: Kiểm tra sine `-20 dBFS` cho LUFS chuẩn (±0.2 dB) và so sánh bài nén vs bài dynamic cho điểm `DR` khác biệt đúng.
  - `tag_editor_roundtrip_lofty`: Ghi tag + ảnh bìa vào bản sao FLAC/MP3 tạm → đọc lại bằng `lofty` & SQLite xác nhận khớp 100%, kiểm tra chặn ghi với virtual `.cue`/`.iso`.
  - `multi_version_grouping_and_smart_playlist`: Kiểm tra gom nhóm `[Remaster]` / `(DSD64)` / `(24/96)` và lọc JSON Focus Filter trả đúng tập track.
  - `m3u8_roundtrip_unicode`: Export & import `.m3u8` có đường dẫn tiếng Việt UTF-8 (relative & absolute).
  - `lyrics_fetcher_parser_and_local_save`: Mock response JSON của LRCLIB và kiểm chứng ghi file `.lrc` cạnh file nhạc gốc, không gọi mạng tự động.

---

## 7. Bước tiếp theo — Chờ duyệt

Kế hoạch **Vesper Next** đã sẵn sàng. Sau khi bạn duyệt `UPGRADE_PLAN_V2.md` (hoặc điều chỉnh ưu tiên/phạm vi nếu muốn), tôi sẽ bắt đầu triển khai **Milestone 1 (`v0.2.0` — Audio Core & Windows Polish)** theo đúng thứ tự:
1. Mở rộng `windows 0.62` features & `types.rs` / `signal_path.rs`
2. WASAPI `705.6/768 kHz` + `OutputBackend` + ASIO pure-Rust COM bridge (`asio_out.rs`)
3. `MemoryPlay` + `VolumeMode` (`HardwareEndpoint` & `Software64BitDithered`) + Headroom/Clip Detector
4. Windows SMTC + File Associations / Single-Instance / Drag-and-Drop
5. Cập nhật UI drawers (`AudioOutputDrawer`, `PlayerBar`, `SignalPathSpectrogramDrawer`, `CommandPalette`) + unit test + `cargo clippy` + build.
