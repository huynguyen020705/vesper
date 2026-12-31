//! Win32 Taskbar Dynamic Island overlay controller & Close-to-Tray lifecycle.
//!
//! Uses a dedicated top-most Tauri overlay window (`"taskbar-island"`) positioned
//! over `Shell_TrayWnd` rather than reparenting into the taskbar (avoiding WebView2
//! black-background bugs and TranslucentTB conflicts on Windows 11).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, SHQueryUserNotificationState, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA,
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    GW_HWNDPREV, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use crate::state::AppState;

/// Window label for the Taskbar Dynamic Island overlay.
pub const ISLAND_WINDOW_LABEL: &str = "taskbar-island";
/// Compact pill height in logical pixels (fits cleanly inside Windows 11 48px taskbar).
pub const COMPACT_HEIGHT_LOGICAL: u32 = 38;
/// Expanded Dynamic Island height in logical pixels (anchored to bottom of compact pill).
pub const EXPANDED_HEIGHT_LOGICAL: u32 = 116;
/// Default horizontal offset from the taskbar left edge in logical pixels.
pub const DEFAULT_LEFT_OFFSET_LOGICAL: i32 = 12;
/// Minimum allowed pill width in logical pixels.
pub const MIN_WIDTH_LOGICAL: u32 = 280;
/// Maximum allowed pill width in logical pixels.
pub const MAX_WIDTH_LOGICAL: u32 = 560;

/// Behavior when the user clicks the main window close (`X`) button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseBehavior {
    #[default]
    WhenPlaying,
    Always,
    Exit,
}

/// Visibility policy for the Taskbar Dynamic Island overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IslandVisibilityMode {
    #[default]
    WhenMinimizedToTray,
    Always,
    Off,
}

/// Primary text mode shown inside the compact Taskbar Dynamic Island pill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IslandDisplayMode {
    TrackInfo,
    #[default]
    SyncedLyrics,
}

fn default_true() -> bool {
    true
}

fn default_width_px() -> u32 {
    380
}

/// Persisted configuration for Close-to-Tray and the Taskbar Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskbarIslandConfig {
    pub close_behavior: CloseBehavior,
    pub visibility_mode: IslandVisibilityMode,
    pub display_mode: IslandDisplayMode,
    #[serde(default = "default_true")]
    pub hover_expand_enabled: bool,
    #[serde(default = "default_true")]
    pub show_mini_fft: bool,
    #[serde(default = "default_width_px")]
    pub width_px: u32,
    pub offset_x_px: Option<i32>,
}

impl Default for TaskbarIslandConfig {
    fn default() -> Self {
        Self {
            close_behavior: CloseBehavior::WhenPlaying,
            visibility_mode: IslandVisibilityMode::WhenMinimizedToTray,
            display_mode: IslandDisplayMode::SyncedLyrics,
            hover_expand_enabled: true,
            show_mini_fft: true,
            width_px: default_width_px(),
            offset_x_px: None,
        }
    }
}

impl TaskbarIslandConfig {
    /// Clamps numeric fields to safe bounds.
    pub fn sanitized(mut self) -> Self {
        self.width_px = self.width_px.clamp(MIN_WIDTH_LOGICAL, MAX_WIDTH_LOGICAL);
        self.offset_x_px = self.offset_x_px.map(|ox| ox.max(0));
        self
    }
}

/// Physical pixel rectangle in virtual desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Grace period (ms) before collapsing after cursor leaves the expanded Island.
pub const HOVER_LEAVE_GRACE_MS: u64 = 160;

impl PhysicalRect {
    /// Returns the exclusive bottom edge coordinate (`y + height`).
    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    /// Returns `true` if physical point `(px, py)` lies inside this rectangle.
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.width && py >= self.y && py < self.y + self.height
    }
}

/// Timer instruction emitted by [`evaluate_hover_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveTimerAction {
    Clear,
    KeepOrStart,
}

/// Output of one cursor hit-test step for the fixed-height Taskbar Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoverStepResult {
    pub expanded: bool,
    pub click_through: bool,
    pub leave_timer: LeaveTimerAction,
}

/// Pure hover + dynamic click-through state machine.
///
/// Keeping the native HWND at fixed expanded height (`116px`) and toggling
/// `WS_EX_TRANSPARENT | WS_EX_LAYERED` eliminates DWM/WebView2 resize flicker
/// when collapsing while ensuring the transparent upper `78px` never blocks clicks.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_hover_step(
    expanded: bool,
    hover_expand_enabled: bool,
    in_compact: bool,
    in_expanded: bool,
    lbutton_down: bool,
    menu_open: bool,
    leave_elapsed_ms: u64,
    grace_ms: u64,
) -> HoverStepResult {
    if !hover_expand_enabled {
        return HoverStepResult {
            expanded: false,
            click_through: false,
            leave_timer: LeaveTimerAction::Clear,
        };
    }
    if menu_open {
        return HoverStepResult {
            expanded,
            click_through: false,
            leave_timer: LeaveTimerAction::Clear,
        };
    }
    if !expanded {
        if in_compact {
            HoverStepResult {
                expanded: true,
                click_through: false,
                leave_timer: LeaveTimerAction::Clear,
            }
        } else {
            HoverStepResult {
                expanded: false,
                click_through: true,
                leave_timer: LeaveTimerAction::Clear,
            }
        }
    } else if in_expanded || lbutton_down {
        HoverStepResult {
            expanded: true,
            click_through: false,
            leave_timer: LeaveTimerAction::Clear,
        }
    } else if leave_elapsed_ms >= grace_ms {
        HoverStepResult {
            expanded: false,
            click_through: !in_compact,
            leave_timer: LeaveTimerAction::Clear,
        }
    } else {
        HoverStepResult {
            expanded: true,
            click_through: false,
            leave_timer: LeaveTimerAction::KeepOrStart,
        }
    }
}

/// Decides whether clicking `X` on the main window should hide to tray instead of exiting.
pub fn should_hide_to_tray(behavior: CloseBehavior, is_playing: bool) -> bool {
    match behavior {
        CloseBehavior::WhenPlaying => is_playing,
        CloseBehavior::Always => true,
        CloseBehavior::Exit => false,
    }
}

/// Decides whether the Taskbar Dynamic Island should be shown under current policy.
pub fn should_show_island(mode: IslandVisibilityMode, main_visible: bool) -> bool {
    match mode {
        IslandVisibilityMode::WhenMinimizedToTray => !main_visible,
        IslandVisibilityMode::Always => true,
        IslandVisibilityMode::Off => false,
    }
}

/// Clamps a logical horizontal offset inside the taskbar bounds at the given DPI scale.
pub fn clamp_logical_offset_x(
    tray_width_phys: i32,
    dpi_scale: f64,
    width_logical: u32,
    offset_x_logical: i32,
) -> i32 {
    let scale = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let clamped_w = width_logical.clamp(MIN_WIDTH_LOGICAL, MAX_WIDTH_LOGICAL) as i32;
    let tray_width_logical = (tray_width_phys.max(0) as f64 / scale).floor() as i32;
    let max_offset = (tray_width_logical - clamped_w).max(0);
    offset_x_logical.clamp(0, max_offset)
}

/// Computes the exact physical pixel rectangle for the Island window anchored to `tray`.
///
/// In Compact mode, the pill is vertically centered inside `Shell_TrayWnd`.
/// In Expanded mode, the height grows upward while preserving the exact bottom edge.
pub fn compute_island_rect(
    tray: PhysicalRect,
    dpi_scale: f64,
    width_logical: u32,
    offset_x_logical: Option<i32>,
    expanded: bool,
) -> PhysicalRect {
    let scale = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let w_clamped = width_logical.clamp(MIN_WIDTH_LOGICAL, MAX_WIDTH_LOGICAL);
    let tray_h = tray.height.max(1);
    let tray_w = tray.width.max(1);

    let compact_h = ((COMPACT_HEIGHT_LOGICAL as f64) * scale)
        .round()
        .clamp(1.0, tray_h as f64) as i32;
    let compact_y = tray.y + (tray_h - compact_h) / 2;
    let anchor_bottom = compact_y + compact_h;

    let (y, height) = if expanded {
        let exp_h = ((EXPANDED_HEIGHT_LOGICAL as f64) * scale).round().max(compact_h as f64) as i32;
        (anchor_bottom - exp_h, exp_h)
    } else {
        (compact_y, compact_h)
    };

    let phys_w = ((w_clamped as f64) * scale)
        .round()
        .clamp(1.0, tray_w as f64) as i32;
    let max_offset = (tray_w - phys_w).max(0);
    let raw_offset = match offset_x_logical {
        Some(ox) => ((ox as f64) * scale).round() as i32,
        None => ((DEFAULT_LEFT_OFFSET_LOGICAL as f64) * scale).round() as i32,
    };
    let x = tray.x + raw_offset.clamp(0, max_offset);

    PhysicalRect {
        x,
        y,
        width: phys_w,
        height,
    }
}

#[derive(Debug, Default)]
struct IslandRuntime {
    desired_visible: bool,
    actually_visible: bool,
    expanded: bool,
    click_through: bool,
    menu_open: bool,
    leave_since: Option<Instant>,
    stop_watcher: bool,
    compact_rect: Option<PhysicalRect>,
    expanded_rect: Option<PhysicalRect>,
    last_rect: Option<PhysicalRect>,
}

/// Thread-safe Win32 Taskbar Dynamic Island controller stored in `AppState`.
#[derive(Default)]
pub struct TaskbarIslandController {
    runtime: Mutex<IslandRuntime>,
    wake: Condvar,
}

impl TaskbarIslandController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_actually_visible(&self) -> bool {
        self.runtime.lock().actually_visible
    }

    pub fn shutdown(&self) {
        let mut rt = self.runtime.lock();
        rt.stop_watcher = true;
        rt.desired_visible = false;
        rt.actually_visible = false;
        self.wake.notify_all();
    }
}

struct TaskbarGeometry {
    tray_hwnd: HWND,
    tray_rect: PhysicalRect,
    monitor_rect: PhysicalRect,
    dpi_scale: f64,
    auto_hidden: bool,
}

/// Creates the transparent overlay `"taskbar-island"` window and applies Win32 styles.
pub fn create_island_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let (initial_width, initial_height) = {
        let state = app.state::<AppState>();
        let cfg = state.taskbar_island_config.lock();
        let h = if cfg.hover_expand_enabled {
            EXPANDED_HEIGHT_LOGICAL
        } else {
            COMPACT_HEIGHT_LOGICAL
        };
        (cfg.width_px as f64, h as f64)
    };

    let window = WebviewWindowBuilder::new(
        app,
        ISLAND_WINDOW_LABEL,
        WebviewUrl::App("index.html?view=island".into()),
    )
    .title("Vesper Island")
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .skip_taskbar(true)
    .always_on_top(true)
    .resizable(false)
    .focused(false)
    .visible(false)
    .background_color(Color(0, 0, 0, 0))
    .inner_size(initial_width, initial_height)
    .build()?;

    if let Ok(hwnd) = window.hwnd() {
        apply_overlay_ex_style(HWND(hwnd.0));
    }

    window.on_menu_event(|win, event| {
        let app = win.app_handle();
        let state = app.state::<AppState>();
        match event.id.as_ref() {
            "island-toggle-display" => {
                let updated = {
                    let mut cfg = state.taskbar_island_config.lock();
                    cfg.display_mode = match cfg.display_mode {
                        IslandDisplayMode::SyncedLyrics => IslandDisplayMode::TrackInfo,
                        IslandDisplayMode::TrackInfo => IslandDisplayMode::SyncedLyrics,
                    };
                    cfg.clone()
                };
                state.save_config();
                let _ = app.emit("ui://taskbar-island-config", &updated);
            }
            "island-toggle-expand" => {
                let updated = {
                    let mut cfg = state.taskbar_island_config.lock();
                    cfg.hover_expand_enabled = !cfg.hover_expand_enabled;
                    cfg.clone()
                };
                state.save_config();
                let _ = app.emit("ui://taskbar-island-config", &updated);
                if !updated.hover_expand_enabled {
                    set_expanded(app, false);
                }
            }
            "island-reset-pos" => {
                let _ = set_offset_x(app, None, true);
            }
            "island-show-main" => {
                restore_main_window(app, false);
            }
            "island-quit" => {
                exit_app(app);
            }
            _ => {}
        }
    });

    Ok(())
}

/// Spawns the lightweight background watcher that sleeps completely while hidden,
/// uses adaptive hover polling (100 ms idle away from taskbar, 16 ms near taskbar/expanded/dragging),
/// and maintains Z-order + fullscreen/auto-hide suppression every ~240 ms.
pub fn spawn_watcher(app: AppHandle) {
    let controller = Arc::clone(&app.state::<AppState>().island_controller);
    let _ = thread::Builder::new()
        .name("vesper-island-watcher".to_owned())
        .spawn(move || {
            let mut last_zorder_tick = Instant::now();
            let mut was_sleeping = true;
            loop {
                let hover_enabled = {
                    let mut rt = controller.runtime.lock();
                    while !rt.desired_visible && !rt.stop_watcher {
                        was_sleeping = true;
                        controller.wake.wait(&mut rt);
                    }
                    if rt.stop_watcher {
                        break;
                    }
                    let enabled = app
                        .state::<AppState>()
                        .taskbar_island_config
                        .lock()
                        .hover_expand_enabled;
                    let wait_dur = if !enabled {
                        Duration::from_millis(250)
                    } else if rt.expanded || rt.menu_open || is_cursor_near_rect(rt.compact_rect) {
                        Duration::from_millis(16)
                    } else {
                        Duration::from_millis(100)
                    };
                    let _ = controller.wake.wait_for(&mut rt, wait_dur);
                    if rt.stop_watcher {
                        break;
                    }
                    if !rt.desired_visible {
                        continue;
                    }
                    enabled
                };

                if was_sleeping
                    || !hover_enabled
                    || last_zorder_tick.elapsed() >= Duration::from_millis(240)
                {
                    was_sleeping = false;
                    last_zorder_tick = Instant::now();
                    tick_island_visibility_and_zorder(&app);
                }
                if hover_enabled {
                    poll_cursor_hover_and_hit_test(&app);
                }
            }
        });
}

fn is_cursor_near_rect(rect: Option<PhysicalRect>) -> bool {
    let Some(r) = rect else {
        return false;
    };
    let mut pt = POINT::default();
    // SAFETY: Standard Win32 cursor query into an initialized `POINT` struct.
    if unsafe { GetCursorPos(&mut pt).is_err() } {
        return false;
    }
    // SAFETY: Queries hardware left mouse button state without mutating window state.
    if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 } {
        return true;
    }
    let margin = 120;
    pt.y >= r.y.saturating_sub(margin) && pt.y <= r.y.saturating_add(r.height + margin)
}

fn tick_island_visibility_and_zorder(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(island_win) = app.get_webview_window(ISLAND_WINDOW_LABEL) else {
        return;
    };
    let Ok(raw_hwnd) = island_win.hwnd() else {
        return;
    };
    let island_hwnd = HWND(raw_hwnd.0);
    let Some(geom) = query_taskbar_geometry() else {
        hide_island_hwnd(&state, island_hwnd, app);
        return;
    };

    let obscured =
        geom.auto_hidden || is_fullscreen_active(island_hwnd, geom.tray_hwnd, geom.monitor_rect);
    if obscured {
        hide_island_hwnd(&state, island_hwnd, app);
        return;
    }

    let cfg = state.taskbar_island_config.lock().clone();
    let (rect, need_show, need_move) = {
        let mut rt = state.island_controller.runtime.lock();
        if !rt.desired_visible || rt.stop_watcher {
            return;
        }
        let compact_rect = compute_island_rect(
            geom.tray_rect,
            geom.dpi_scale,
            cfg.width_px,
            cfg.offset_x_px,
            false,
        );
        let expanded_rect = compute_island_rect(
            geom.tray_rect,
            geom.dpi_scale,
            cfg.width_px,
            cfg.offset_x_px,
            true,
        );
        // Keep HWND height fixed based strictly on policy — never resize on hover enter/leave.
        let next_rect = if cfg.hover_expand_enabled {
            expanded_rect
        } else {
            compact_rect
        };
        let need_move = rt.last_rect != Some(next_rect);
        let need_show = !rt.actually_visible;
        rt.compact_rect = Some(compact_rect);
        rt.expanded_rect = Some(expanded_rect);
        rt.last_rect = Some(next_rect);
        rt.actually_visible = true;
        (next_rect, need_show, need_move)
    };

    if need_move || need_show {
        apply_rect_and_show(island_hwnd, rect, need_show);
        if need_show {
            if cfg.hover_expand_enabled {
                poll_cursor_hover_and_hit_test(app);
            } else {
                state.island_controller.runtime.lock().click_through = false;
                set_hwnd_click_through(island_hwnd, false);
            }
            let _ = app.emit("ui://island-visibility", true);
        }
    } else {
        ensure_z_order_above_tray(island_hwnd, geom.tray_hwnd);
    }
}

fn poll_cursor_hover_and_hit_test(app: &AppHandle) {
    let state = app.state::<AppState>();
    let hover_expand_enabled = state.taskbar_island_config.lock().hover_expand_enabled;
    let Some(island_win) = app.get_webview_window(ISLAND_WINDOW_LABEL) else {
        return;
    };
    let Ok(raw_hwnd) = island_win.hwnd() else {
        return;
    };
    let island_hwnd = HWND(raw_hwnd.0);

    let mut pt = POINT::default();
    // SAFETY: Standard Win32 cursor query into an initialized `POINT` struct.
    let cursor_ok = unsafe { GetCursorPos(&mut pt).is_ok() };
    // SAFETY: Queries the current hardware left mouse button state without altering window state.
    let lbutton_down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 };

    let (hover_changed, ct_changed) = {
        let mut rt = state.island_controller.runtime.lock();
        if !rt.actually_visible {
            return;
        }
        let (Some(compact_rect), Some(expanded_rect)) = (rt.compact_rect, rt.expanded_rect) else {
            return;
        };
        let in_compact = cursor_ok && compact_rect.contains(pt.x, pt.y);
        let in_expanded = cursor_ok && expanded_rect.contains(pt.x, pt.y);
        let leave_elapsed_ms = rt
            .leave_since
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);

        let step = evaluate_hover_step(
            rt.expanded,
            hover_expand_enabled,
            in_compact,
            in_expanded,
            lbutton_down,
            rt.menu_open,
            leave_elapsed_ms,
            HOVER_LEAVE_GRACE_MS,
        );

        match step.leave_timer {
            LeaveTimerAction::Clear => rt.leave_since = None,
            LeaveTimerAction::KeepOrStart => {
                if rt.leave_since.is_none() {
                    rt.leave_since = Some(Instant::now());
                }
            }
        }

        let hover_changed = if rt.expanded != step.expanded {
            rt.expanded = step.expanded;
            Some(step.expanded)
        } else {
            None
        };
        let ct_changed = if rt.click_through != step.click_through {
            rt.click_through = step.click_through;
            Some(step.click_through)
        } else {
            None
        };
        (hover_changed, ct_changed)
    };

    if let Some(ct) = ct_changed {
        set_hwnd_click_through(island_hwnd, ct);
    }
    if let Some(exp) = hover_changed {
        let _ = app.emit("ui://island-hover", exp);
    }
}

fn hide_island_hwnd(state: &AppState, island_hwnd: HWND, app: &AppHandle) {
    let (was_visible, was_expanded) = {
        let mut rt = state.island_controller.runtime.lock();
        let prev_vis = rt.actually_visible;
        let prev_exp = rt.expanded;
        rt.actually_visible = false;
        rt.expanded = false;
        rt.leave_since = None;
        rt.menu_open = false;
        (prev_vis, prev_exp)
    };
    // SAFETY: `island_hwnd` is a valid top-level window handle owned by this process.
    unsafe {
        let _ = ShowWindow(island_hwnd, SW_HIDE);
    }
    if was_expanded {
        let _ = app.emit("ui://island-hover", false);
    }
    if was_visible {
        let _ = app.emit("ui://island-visibility", false);
    }
}

/// Evaluates policy (`visibility_mode` + `main_visible`) and syncs Island visibility immediately.
pub fn sync_island_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    let cfg = state.taskbar_island_config.lock().clone();
    let main_visible = state.main_visible.load(Ordering::Relaxed);
    let want = should_show_island(cfg.visibility_mode, main_visible);

    {
        let mut rt = state.island_controller.runtime.lock();
        rt.desired_visible = want;
        if !want {
            rt.expanded = false;
        }
        state.island_controller.wake.notify_all();
    }

    if want {
        tick_island_visibility_and_zorder(app);
    } else if let Some(island_win) = app.get_webview_window(ISLAND_WINDOW_LABEL)
        && let Ok(raw_hwnd) = island_win.hwnd()
    {
        hide_island_hwnd(&state, HWND(raw_hwnd.0), app);
    }
}

/// Updates hover state without resizing the HWND when `hover_expand_enabled` is active.
///
/// Kept for IPC compatibility; only resizes down to compact if hover-expand is disabled.
pub fn set_expanded(app: &AppHandle, expanded: bool) {
    let state = app.state::<AppState>();
    let cfg = state.taskbar_island_config.lock().clone();
    let effective_expanded = expanded && cfg.hover_expand_enabled;

    let hover_changed = {
        let mut rt = state.island_controller.runtime.lock();
        rt.leave_since = None;
        if rt.expanded != effective_expanded {
            rt.expanded = effective_expanded;
            Some(effective_expanded)
        } else {
            None
        }
    };

    if let Some(exp) = hover_changed {
        let _ = app.emit("ui://island-hover", exp);
    }

    if !cfg.hover_expand_enabled {
        tick_island_visibility_and_zorder(app);
    }
}

/// Updates the Island horizontal offset (clamped to taskbar width), optionally persisting it.
pub fn set_offset_x(
    app: &AppHandle,
    offset_x: Option<i32>,
    persist: bool,
) -> TaskbarIslandConfig {
    let state = app.state::<AppState>();
    let geom = query_taskbar_geometry();

    let updated = {
        let mut cfg = state.taskbar_island_config.lock();
        cfg.offset_x_px = offset_x.map(|ox| match &geom {
            Some(g) => clamp_logical_offset_x(g.tray_rect.width, g.dpi_scale, cfg.width_px, ox),
            None => ox.max(0),
        });
        cfg.clone()
    };

    if let (Some(g), Some(island_win)) = (geom, app.get_webview_window(ISLAND_WINDOW_LABEL))
        && let Ok(raw_hwnd) = island_win.hwnd()
    {
        let maybe_rect = {
            let mut rt = state.island_controller.runtime.lock();
            if !rt.actually_visible {
                None
            } else {
                let compact_rect = compute_island_rect(
                    g.tray_rect,
                    g.dpi_scale,
                    updated.width_px,
                    updated.offset_x_px,
                    false,
                );
                let expanded_rect = compute_island_rect(
                    g.tray_rect,
                    g.dpi_scale,
                    updated.width_px,
                    updated.offset_x_px,
                    true,
                );
                let rect = if updated.hover_expand_enabled {
                    expanded_rect
                } else {
                    compact_rect
                };
                rt.compact_rect = Some(compact_rect);
                rt.expanded_rect = Some(expanded_rect);
                rt.last_rect = Some(rect);
                Some(rect)
            }
        };
        if let Some(rect) = maybe_rect {
            apply_rect_and_show(HWND(raw_hwnd.0), rect, false);
        }
    }

    if persist {
        state.save_config();
        let _ = app.emit("ui://taskbar-island-config", &updated);
    }

    updated
}

/// Hides the main Vesper window to the System Tray and updates Taskbar Island visibility.
pub fn hide_main_to_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.main_visible.store(false, Ordering::Relaxed);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    let _ = app.emit("ui://main-visibility", false);
    sync_island_state(app);
}

/// Restores, unminimizes, and focuses the main Vesper window, optionally opening Island settings.
pub fn restore_main_window(app: &AppHandle, open_island_settings: bool) {
    let state = app.state::<AppState>();
    state.main_visible.store(true, Ordering::Relaxed);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
    let _ = app.emit("ui://main-visibility", true);
    if open_island_settings {
        let _ = app.emit("ui://open-island-settings", ());
    }
    sync_island_state(app);
}

/// Cleanly exits both `main` and `taskbar-island` windows and stops the watcher thread.
pub fn exit_app(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.flush_play_history();
    state.save_config();
    state.app_exiting.store(true, Ordering::Relaxed);
    state.engine.stop();
    let _ = state.watcher.lock().take();
    state.fft_wake.notify_all();
    state.island_controller.shutdown();
    if let Some(island) = app.get_webview_window(ISLAND_WINDOW_LABEL) {
        let _ = island.hide();
    }
    app.exit(0);
}

/// Opens a native Win32 context menu anchored to the Taskbar Dynamic Island window.
pub fn show_native_context_menu(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let cfg = state.taskbar_island_config.lock().clone();
    let Some(island) = app.get_webview_window(ISLAND_WINDOW_LABEL) else {
        return Err("taskbar-island window not available".to_owned());
    };

    let toggle_label = match cfg.display_mode {
        IslandDisplayMode::SyncedLyrics => "Switch to Track Info",
        IslandDisplayMode::TrackInfo => "Switch to Synced Lyrics",
    };
    let toggle_display = MenuItem::with_id(app, "island-toggle-display", toggle_label, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let toggle_expand = CheckMenuItem::with_id(
        app,
        "island-toggle-expand",
        "Hover Expand",
        true,
        cfg.hover_expand_enabled,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let reset_pos = MenuItem::with_id(app, "island-reset-pos", "Reset Position", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let sep = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let show_main = MenuItem::with_id(app, "island-show-main", "Show Vesper", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let quit = MenuItem::with_id(app, "island-quit", "Quit Vesper", true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[&toggle_display, &toggle_expand, &reset_pos, &sep, &show_main, &quit],
    )
    .map_err(|e| e.to_string())?;

    let raw_hwnd = island.hwnd().ok().map(|h| HWND(h.0));
    if let Some(hwnd) = raw_hwnd {
        {
            let mut rt = state.island_controller.runtime.lock();
            rt.menu_open = true;
            rt.click_through = false;
            rt.leave_since = None;
        }
        set_hwnd_click_through(hwnd, false);
        // SAFETY: Setting foreground before popping up a native menu ensures outside clicks dismiss it.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    let res = island.popup_menu(&menu).map_err(|e| e.to_string());
    state.island_controller.runtime.lock().menu_open = false;
    res
}

/// Toggles ONLY `WS_EX_TRANSPARENT | WS_EX_LAYERED` on `GWL_EXSTYLE` without calling
/// `SetWindowPos`, `SWP_FRAMECHANGED`, or `SetLayeredWindowAttributes` (zero repaint/flicker).
fn set_hwnd_click_through(hwnd: HWND, click_through: bool) {
    let ct_bits = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
    let keep_bits = (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize;
    let clear_bits = WS_EX_APPWINDOW.0 as isize;
    // SAFETY: `hwnd` is our valid top-level overlay window handle owned by this process.
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut updated = (current | keep_bits) & !clear_bits;
        if click_through {
            updated |= ct_bits;
        } else {
            updated &= !ct_bits;
        }
        if updated != current {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
        }
    }
}

fn apply_overlay_ex_style(hwnd: HWND) {
    // SAFETY: `hwnd` is the valid native handle of our freshly built `taskbar-island` window.
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let updated = (current | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize)
            & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

fn apply_rect_and_show(hwnd: HWND, rect: PhysicalRect, show_now: bool) {
    // SAFETY: `hwnd` is our valid top-level overlay window handle; flags prevent stealing focus.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        if show_now {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn ensure_z_order_above_tray(island_hwnd: HWND, tray_hwnd: HWND) {
    // SAFETY: `tray_hwnd` and `island_hwnd` are queried top-level HWNDs; iteration is capped at 64.
    unsafe {
        let mut cursor = GetWindow(tray_hwnd, GW_HWNDPREV).ok();
        let mut above = false;
        for _ in 0..64 {
            let Some(hwnd) = cursor else {
                break;
            };
            if hwnd == island_hwnd {
                above = true;
                break;
            }
            cursor = GetWindow(hwnd, GW_HWNDPREV).ok();
        }
        if !above {
            let _ = SetWindowPos(
                island_hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }
}

fn query_taskbar_geometry() -> Option<TaskbarGeometry> {
    // SAFETY: Standard Win32 shell/window geometry queries with initialized output structs.
    unsafe {
        let tray_hwnd = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        if tray_hwnd.0.is_null() {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(tray_hwnd, &mut r).is_err() {
            return None;
        }
        let tray_rect = PhysicalRect {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        };
        if tray_rect.width <= 0 || tray_rect.height <= 0 {
            return None;
        }

        let mon = MonitorFromWindow(tray_hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor_rect = if GetMonitorInfoW(mon, &mut mi).as_bool() {
            PhysicalRect {
                x: mi.rcMonitor.left,
                y: mi.rcMonitor.top,
                width: mi.rcMonitor.right - mi.rcMonitor.left,
                height: mi.rcMonitor.bottom - mi.rcMonitor.top,
            }
        } else {
            tray_rect
        };

        let dpi = GetDpiForWindow(tray_hwnd);
        let dpi_scale = if dpi >= 96 { dpi as f64 / 96.0 } else { 1.0 };

        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let state_bits = SHAppBarMessage(ABM_GETSTATE, &mut abd);
        let auto_hide_enabled = (state_bits & ABS_AUTOHIDE as usize) != 0;
        let auto_hidden = if auto_hide_enabled {
            let vis_left = r.left.max(monitor_rect.x);
            let vis_top = r.top.max(monitor_rect.y);
            let vis_right = r.right.min(monitor_rect.x + monitor_rect.width);
            let vis_bottom = r.bottom.min(monitor_rect.y + monitor_rect.height);
            let vis_w = (vis_right - vis_left).max(0);
            let vis_h = (vis_bottom - vis_top).max(0);
            let threshold = (6.0 * dpi_scale).round() as i32;
            vis_h <= threshold || vis_w <= threshold
        } else {
            false
        };

        Some(TaskbarGeometry {
            tray_hwnd,
            tray_rect,
            monitor_rect,
            dpi_scale,
            auto_hidden,
        })
    }
}

fn is_fullscreen_active(island_hwnd: HWND, tray_hwnd: HWND, monitor_rect: PhysicalRect) -> bool {
    // SAFETY: Queries Windows shell notification state and foreground window rect/class safely.
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState()
            && matches!(
                state,
                QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE | QUNS_BUSY
            )
        {
            return true;
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == island_hwnd || fg == tray_hwnd {
            return false;
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }

        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }
        fg_rect.left <= monitor_rect.x
            && fg_rect.top <= monitor_rect.y
            && fg_rect.right >= monitor_rect.x + monitor_rect.width
            && fg_rect.bottom >= monitor_rect.y + monitor_rect.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PersistedConfig;

    #[test]
    fn width_clamp_and_config_sanitization() {
        let low = TaskbarIslandConfig {
            width_px: 120,
            offset_x_px: Some(-40),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(low.width_px, MIN_WIDTH_LOGICAL);
        assert_eq!(low.offset_x_px, Some(0));

        let high = TaskbarIslandConfig {
            width_px: 999,
            offset_x_px: Some(200),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(high.width_px, MAX_WIDTH_LOGICAL);
        assert_eq!(high.offset_x_px, Some(200));
    }

    #[test]
    fn compute_island_rect_centers_vertically_and_anchors_bottom_on_expand() {
        // 1920x1080 display at 100% DPI: taskbar is 48px tall at y=1032.
        let tray_100 = PhysicalRect {
            x: 0,
            y: 1032,
            width: 1920,
            height: 48,
        };
        let compact = compute_island_rect(tray_100, 1.0, 380, None, false);
        assert_eq!(compact.x, 12);
        assert_eq!(compact.y, 1037); // 1032 + (48 - 38) / 2
        assert_eq!(compact.width, 380);
        assert_eq!(compact.height, 38);
        assert_eq!(compact.bottom(), 1075);

        let expanded = compute_island_rect(tray_100, 1.0, 380, None, true);
        assert_eq!(expanded.x, compact.x);
        assert_eq!(expanded.width, compact.width);
        assert_eq!(expanded.height, EXPANDED_HEIGHT_LOGICAL as i32);
        // Bottom edge must stay pinned exactly at the compact pill's bottom.
        assert_eq!(expanded.bottom(), compact.bottom());

        // Also check 150% DPI (72px tall taskbar on 2880x1620).
        let tray_150 = PhysicalRect {
            x: 0,
            y: 1548,
            width: 2880,
            height: 72,
        };
        let c150 = compute_island_rect(tray_150, 1.5, 380, Some(100), false);
        let e150 = compute_island_rect(tray_150, 1.5, 380, Some(100), true);
        assert_eq!(c150.height, 57);
        assert_eq!(c150.y, 1555); // 1548 + (72 - 57) / 2
        assert_eq!(e150.bottom(), c150.bottom());
    }

    #[test]
    fn offset_x_clamping_across_dpi_scales_100_125_150() {
        // 1920px taskbar width at 100%, 125%, 150% DPI.
        assert_eq!(clamp_logical_offset_x(1920, 1.0, 380, -50), 0);
        assert_eq!(clamp_logical_offset_x(1920, 1.0, 380, 9999), 1540);
        assert_eq!(clamp_logical_offset_x(1920, 1.25, 380, 9999), 1156); // floor(1536) - 380
        assert_eq!(clamp_logical_offset_x(1920, 1.5, 380, 9999), 900); // floor(1280) - 380

        // When taskbar width <= pill width, offset clamps to 0.
        assert_eq!(clamp_logical_offset_x(300, 1.0, 380, 50), 0);
    }

    #[test]
    fn close_behavior_and_visibility_mode_decisions() {
        assert!(should_hide_to_tray(CloseBehavior::WhenPlaying, true));
        assert!(!should_hide_to_tray(CloseBehavior::WhenPlaying, false));
        assert!(should_hide_to_tray(CloseBehavior::Always, true));
        assert!(should_hide_to_tray(CloseBehavior::Always, false));
        assert!(!should_hide_to_tray(CloseBehavior::Exit, true));
        assert!(!should_hide_to_tray(CloseBehavior::Exit, false));

        assert!(should_show_island(IslandVisibilityMode::WhenMinimizedToTray, false));
        assert!(!should_show_island(IslandVisibilityMode::WhenMinimizedToTray, true));
        assert!(should_show_island(IslandVisibilityMode::Always, false));
        assert!(should_show_island(IslandVisibilityMode::Always, true));
        assert!(!should_show_island(IslandVisibilityMode::Off, false));
        assert!(!should_show_island(IslandVisibilityMode::Off, true));
    }

    #[test]
    fn persisted_config_backward_compatibility_without_taskbar_island() {
        let mut value = serde_json::to_value(PersistedConfig {
            watched_folders: vec!["D:\\Music".to_owned()],
            ..Default::default()
        })
        .expect("default config should serialize");
        value
            .as_object_mut()
            .expect("root should be object")
            .remove("taskbarIsland");
        let legacy_json = serde_json::to_string(&value).expect("should stringify legacy json");

        let parsed: PersistedConfig =
            serde_json::from_str(&legacy_json).expect("legacy config.json should parse cleanly");
        assert_eq!(parsed.watched_folders, vec!["D:\\Music"]);
        assert_eq!(parsed.taskbar_island, TaskbarIslandConfig::default());
        assert_eq!(parsed.taskbar_island.close_behavior, CloseBehavior::WhenPlaying);
        assert_eq!(
            parsed.taskbar_island.visibility_mode,
            IslandVisibilityMode::WhenMinimizedToTray
        );
        assert_eq!(parsed.taskbar_island.display_mode, IslandDisplayMode::SyncedLyrics);
        assert!(parsed.taskbar_island.hover_expand_enabled);
        assert!(parsed.taskbar_island.show_mini_fft);
        assert_eq!(parsed.taskbar_island.width_px, 380);
        assert_eq!(parsed.taskbar_island.offset_x_px, None);
    }

    #[test]
    fn physical_rect_contains_and_hover_click_through_state_machine() {
        let compact = PhysicalRect {
            x: 12,
            y: 1037,
            width: 380,
            height: 38,
        };
        let expanded = PhysicalRect {
            x: 12,
            y: 959,
            width: 380,
            height: 116,
        };

        assert!(compact.contains(12, 1037));
        assert!(compact.contains(391, 1074));
        assert!(!compact.contains(392, 1037));
        assert!(!compact.contains(100, 990));
        assert!(expanded.contains(100, 990));

        // While collapsed, cursor in upper transparent 78px stays click-through and collapsed.
        let upper_idle = evaluate_hover_step(false, true, false, true, false, false, 0, 160);
        assert_eq!(
            upper_idle,
            HoverStepResult {
                expanded: false,
                click_through: true,
                leave_timer: LeaveTimerAction::Clear,
            }
        );

        // Moving into compact pill expands immediately and disables click-through.
        let enter_compact = evaluate_hover_step(false, true, true, true, false, false, 0, 160);
        assert_eq!(
            enter_compact,
            HoverStepResult {
                expanded: true,
                click_through: false,
                leave_timer: LeaveTimerAction::Clear,
            }
        );

        // Leaving while dragging (lbutton down) keeps expanded and interactive.
        let drag_lock = evaluate_hover_step(true, true, false, false, true, false, 500, 160);
        assert_eq!(
            drag_lock,
            HoverStepResult {
                expanded: true,
                click_through: false,
                leave_timer: LeaveTimerAction::Clear,
            }
        );

        // Leaving before grace window keeps expanded and starts/keeps leave timer.
        let leaving = evaluate_hover_step(true, true, false, false, false, false, 80, 160);
        assert_eq!(
            leaving,
            HoverStepResult {
                expanded: true,
                click_through: false,
                leave_timer: LeaveTimerAction::KeepOrStart,
            }
        );

        // After grace window, collapses and immediately restores click-through.
        let collapsed = evaluate_hover_step(true, true, false, false, false, false, 160, 160);
        assert_eq!(
            collapsed,
            HoverStepResult {
                expanded: false,
                click_through: true,
                leave_timer: LeaveTimerAction::Clear,
            }
        );

        // Context menu open keeps interactivity enabled.
        let menu_lock = evaluate_hover_step(true, true, false, false, false, true, 500, 160);
        assert_eq!(
            menu_lock,
            HoverStepResult {
                expanded: true,
                click_through: false,
                leave_timer: LeaveTimerAction::Clear,
            }
        );

        // When hover-expand is disabled, stay compact and non-click-through.
        let disabled = evaluate_hover_step(true, false, false, false, false, false, 0, 160);
        assert_eq!(
            disabled,
            HoverStepResult {
                expanded: false,
                click_through: false,
                leave_timer: LeaveTimerAction::Clear,
            }
        );
    }
}
