#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Laminar Monitor — standalone zero-dependency Windows D3D11 GPU & audio stream inspector.
//! Chrome uses pure-Rust Direct2D + DirectWrite styled after the PlexusOS "Smoke" design system.

mod gpu_view;
mod test_sender;
mod ui_d2d;

use gpu_view::GpuView;
use laminar_d3d11::{
    create_headless_d3d11_device, FrameMetadata, LaminarReceiver, PollStatus, SenderSelector,
};
use laminar_monitor::telemetry::{
    channel_layout_label, AudioMeterBank, TelemetryTracker, CHANNEL_LABELS,
};
use laminar_proto::{
    clean_all_orphans, discover_streams, dxgi_format_name, qpc_now_ns, AlphaMode, ColorSpace,
    ProtocolKind, StreamInfo,
};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};
use test_sender::{TestSenderHandle, TEST_SENDER_NAME};
use ui_d2d::{
    Align, D2dUi, RectF, COL_ACCENT, COL_ACCENT_HOVER, COL_ACCENT_INK, COL_ACCENT_TINT, COL_AMBER,
    COL_CRIMSON, COL_CRIMSON_TINT, COL_EMBER, COL_EMERALD, COL_HI, COL_LIFT, COL_LINE,
    COL_LINE_STRONG, COL_LO, COL_METER_TRACK, COL_MID, COL_NAV_ACTIVE, COL_PANEL, COL_RAISED,
    COL_VIOLET_TEXT, COL_VIOLET_TINT, COL_WASH, COL_WASH_HOVER,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_F5, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, IsZoomed, LoadCursorW,
    MoveWindow, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOP,
    IDC_ARROW, IDC_HAND, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, PM_REMOVE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_QUIT,
    WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

// PlexusOS Smoke layout constants (DIPs).
const TITLEBAR_H: f32 = 40.0;
const CAPTION_BTN_W: f32 = 46.0;
const SIDEBAR_W: f32 = 248.0;
const TOOLBAR_H: f32 = 52.0;
const BOTTOM_H: f32 = 144.0;
const PANEL_RADIUS: f32 = 16.0;
const RESIZE_BORDER: f32 = 6.0;
const VIEWPORT_PAD: f32 = 14.0;
const TIMER_TICK_MS: u64 = 16;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitAction {
    Minimize,
    Maximize,
    Close,
    SelectSender(usize),
    Refresh,
    ToggleTestCard,
    CleanOrphans,
    ToggleCheckerboard,
    ToggleForceCrossGpu,
}

#[derive(Clone, Copy)]
struct HitZone {
    rect: RectF,
    action: HitAction,
}

struct AppState {
    hwnd: HWND,
    view_hwnd: HWND,
    gpu_view: GpuView,
    d2d: D2dUi,
    receiver: LaminarReceiver,
    streams: Vec<StreamInfo>,
    selected_name: Option<String>,
    last_meta: Option<FrameMetadata>,
    telemetry: TelemetryTracker,
    meters: AudioMeterBank,
    audio_scratch: Vec<f32>,
    checkerboard: bool,
    force_cross_gpu: bool,
    test_sender: Option<TestSenderHandle>,
    toast_text: String,
    toast_until: Option<Instant>,
    hit_zones: Vec<HitZone>,
    hover_action: Option<HitAction>,
    tracking_leave: bool,
    last_discovery: Instant,
    last_tick: Instant,
    dpi: f32,
    client_w_px: i32,
    client_h_px: i32,
}

impl AppState {
    fn dpi_scale(&self) -> f32 {
        (self.dpi / 96.0).max(0.5)
    }

    fn client_w_dip(&self) -> f32 {
        self.client_w_px as f32 / self.dpi_scale()
    }

    fn client_h_dip(&self) -> f32 {
        self.client_h_px as f32 / self.dpi_scale()
    }

    fn refresh_streams(&mut self) {
        self.streams = discover_streams();
        if let Some(ref sel) = self.selected_name {
            if !self.streams.iter().any(|s| &s.name == sel) && self.test_sender.is_none() {
                self.selected_name = self.streams.first().map(|s| s.name.clone());
                self.receiver.disconnect();
                self.gpu_view.clear_cached_srv();
                self.telemetry.reset();
                self.meters.reset();
                self.last_meta = None;
            }
        } else if let Some(first) = self.streams.first() {
            self.selected_name = Some(first.name.clone());
        }
        self.last_discovery = Instant::now();
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = msg.into();
        self.toast_until = Some(Instant::now() + Duration::from_secs(4));
    }

    fn active_toast(&self) -> Option<&str> {
        if let Some(until) = self.toast_until {
            if Instant::now() < until {
                return Some(self.toast_text.as_str());
            }
        }
        None
    }

    fn viewport_rect_dip(&self) -> RectF {
        let cw = self.client_w_dip();
        let ch = self.client_h_dip();
        let left = SIDEBAR_W + VIEWPORT_PAD;
        let top = TITLEBAR_H + TOOLBAR_H;
        let right = (cw - VIEWPORT_PAD).max(left + 1.0);
        let bottom = (ch - BOTTOM_H - 6.0).max(top + 1.0);
        RectF::new(left, top, right, bottom)
    }

    fn layout_child_view(&mut self) {
        let s = self.dpi_scale();
        let vp = self.viewport_rect_dip();
        let vx = (vp.left * s).round() as i32;
        let vy = (vp.top * s).round() as i32;
        let vw = ((vp.width() * s).round() as i32).max(1);
        let vh = ((vp.height() * s).round() as i32).max(1);
        unsafe {
            let _ = MoveWindow(self.view_hwnd, vx, vy, vw, vh, true);
        }
        self.gpu_view.resize(vw as u32, vh as u32);
    }

    fn handle_action(&mut self, action: HitAction) {
        match action {
            HitAction::Minimize => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                return;
            },
            HitAction::Maximize => unsafe {
                let zoomed = IsZoomed(self.hwnd).as_bool();
                let _ = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                return;
            },
            HitAction::Close => unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                return;
            },
            HitAction::SelectSender(idx) => {
                if let Some(info) = self.streams.get(idx) {
                    if self.selected_name.as_deref() != Some(info.name.as_str()) {
                        self.selected_name = Some(info.name.clone());
                        self.receiver.disconnect();
                        self.gpu_view.clear_cached_srv();
                        self.telemetry.reset();
                        self.meters.reset();
                        self.last_meta = None;
                    }
                }
            }
            HitAction::Refresh => {
                self.refresh_streams();
                self.set_toast(format!("Found {} active sender(s)", self.streams.len()));
            }
            HitAction::ToggleTestCard => {
                if let Some(mut handle) = self.test_sender.take() {
                    handle.stop();
                    self.set_toast("Test card stopped");
                    self.refresh_streams();
                } else {
                    match TestSenderHandle::start() {
                        Ok(handle) => {
                            self.test_sender = Some(handle);
                            self.selected_name = Some(TEST_SENDER_NAME.to_string());
                            self.receiver.disconnect();
                            self.gpu_view.clear_cached_srv();
                            self.telemetry.reset();
                            self.meters.reset();
                            self.last_meta = None;
                            self.set_toast("Broadcasting test card + 440 Hz tone");
                            self.refresh_streams();
                        }
                        Err(e) => {
                            self.set_toast(format!("Test card error: {e}"));
                        }
                    }
                }
            }
            HitAction::CleanOrphans => {
                let (lam, sp) = clean_all_orphans();
                self.refresh_streams();
                self.set_toast(format!("Cleaned {lam} Laminar, {sp} Spout2 orphan(s)"));
            }
            HitAction::ToggleCheckerboard => {
                self.checkerboard = !self.checkerboard;
            }
            HitAction::ToggleForceCrossGpu => {
                self.force_cross_gpu = !self.force_cross_gpu;
                self.receiver
                    .set_force_cross_gpu_fallback(self.force_cross_gpu);
                self.gpu_view.clear_cached_srv();
                self.set_toast(if self.force_cross_gpu {
                    "Cross-GPU staging fallback forced ON"
                } else {
                    "Zero-copy NT handle mode restored"
                });
            }
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt_sec = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        if now.duration_since(self.last_discovery) >= Duration::from_millis(800) {
            self.refresh_streams();
        }

        if let Some(ref target) = self.selected_name.clone() {
            let selector = SenderSelector::Pinned(target.clone());
            match self.receiver.poll_frame(&selector) {
                PollStatus::Updated(meta) => {
                    self.last_meta = Some(meta);
                    self.telemetry.record_frame(qpc_now_ns());
                }
                PollStatus::NoNewFrame => {}
                PollStatus::Disconnected => {
                    if self.last_meta.is_some() {
                        self.last_meta = None;
                        self.gpu_view.clear_cached_srv();
                        self.telemetry.reset();
                    }
                }
            }
            while let Some(am) = self.receiver.poll_audio(&mut self.audio_scratch, 2048) {
                self.meters
                    .push_interleaved(&self.audio_scratch, am.channels, am.sample_rate);
            }
        }
        self.meters.decay_frame(dt_sec);

        if let (Some(tex), Some(meta)) = (self.receiver.current_texture(), self.last_meta) {
            self.gpu_view.render(Some((tex, meta)), self.checkerboard);
        } else {
            self.gpu_view.render(None, self.checkerboard);
        }
    }
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn hit_test(zones: &[HitZone], x: f32, y: f32) -> Option<HitAction> {
    zones
        .iter()
        .find(|z| z.rect.contains(x, y))
        .map(|z| z.action)
}

fn paint_ui(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _ = BeginPaint(hwnd, &mut ps);
    }
    let is_maximized = unsafe { IsZoomed(hwnd).as_bool() };

    APP.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(app) = borrow.as_mut() else {
            return;
        };

        let cw_px = app.client_w_px.max(1) as u32;
        let ch_px = app.client_h_px.max(1) as u32;
        if app.d2d.ensure_target(hwnd, cw_px, ch_px).is_err() {
            return;
        }
        if !app.d2d.begin_draw() {
            return;
        }

        let cw = app.client_w_dip();
        let ch = app.client_h_dip();
        app.hit_zones.clear();

        // 1. Custom 40px PlexusOS Smoke Title Bar (on COL_INK).
        app.d2d.draw_plexus_mark(16.0, 11.5, 17.0);
        app.d2d.draw_text(
            "Laminar Monitor",
            RectF::new(42.0, 0.0, 154.0, TITLEBAR_H),
            COL_MID,
            &app.d2d.fonts.title_bar,
            Align::Left,
        );
        app.d2d.draw_chip(
            RectF::new(152.0, 11.0, 198.0, 29.0),
            &format!("v{APP_VERSION}"),
            COL_NAV_ACTIVE,
            COL_MID,
        );

        let min_r = RectF::new(
            cw - CAPTION_BTN_W * 3.0,
            0.0,
            cw - CAPTION_BTN_W * 2.0,
            TITLEBAR_H,
        );
        let max_r = RectF::new(
            cw - CAPTION_BTN_W * 2.0,
            0.0,
            cw - CAPTION_BTN_W,
            TITLEBAR_H,
        );
        let close_r = RectF::new(cw - CAPTION_BTN_W, 0.0, cw, TITLEBAR_H);
        let cap_hover = match app.hover_action {
            Some(HitAction::Minimize) => Some(0),
            Some(HitAction::Maximize) => Some(1),
            Some(HitAction::Close) => Some(2),
            _ => None,
        };
        app.d2d
            .draw_caption_icons(min_r, max_r, close_r, is_maximized, cap_hover);
        app.hit_zones.push(HitZone {
            rect: min_r,
            action: HitAction::Minimize,
        });
        app.hit_zones.push(HitZone {
            rect: max_r,
            action: HitAction::Maximize,
        });
        app.hit_zones.push(HitZone {
            rect: close_r,
            action: HitAction::Close,
        });

        // 2. Open COL_INK Left Sidebar (248 DIP).
        let sb_header_y = TITLEBAR_H + 14.0;
        app.d2d.draw_text(
            &format!("Active Senders ({})", app.streams.len()),
            RectF::new(18.0, sb_header_y, SIDEBAR_W - 78.0, sb_header_y + 26.0),
            COL_MID,
            &app.d2d.fonts.section,
            Align::Left,
        );
        let refresh_r = RectF::new(
            SIDEBAR_W - 74.0,
            sb_header_y + 1.0,
            SIDEBAR_W - 14.0,
            sb_header_y + 25.0,
        );
        let rf_hov = app.hover_action == Some(HitAction::Refresh);
        app.d2d.fill_and_stroke_round_rect(
            refresh_r,
            7.0,
            if rf_hov { COL_LIFT } else { COL_RAISED },
            COL_LINE_STRONG,
        );
        app.d2d.draw_text(
            "Refresh",
            refresh_r,
            if rf_hov { COL_HI } else { COL_MID },
            &app.d2d.fonts.small,
            Align::Center,
        );
        app.hit_zones.push(HitZone {
            rect: refresh_r,
            action: HitAction::Refresh,
        });

        let mut y = sb_header_y + 38.0;
        let max_y = ch - 134.0;
        if app.streams.is_empty() {
            let empty_r = RectF::new(12.0, y, SIDEBAR_W - 12.0, y + 66.0);
            app.d2d
                .fill_and_stroke_round_rect(empty_r, 10.0, COL_WASH, COL_LINE);
            app.d2d.draw_text(
                "No senders detected",
                RectF::new(24.0, y + 12.0, SIDEBAR_W - 24.0, y + 32.0),
                COL_MID,
                &app.d2d.fonts.body_bold,
                Align::Left,
            );
            app.d2d.draw_text(
                "Start the test card or open OBS.",
                RectF::new(24.0, y + 34.0, SIDEBAR_W - 24.0, y + 54.0),
                COL_LO,
                &app.d2d.fonts.small,
                Align::Left,
            );
        } else {
            for (i, s) in app.streams.iter().enumerate() {
                if y + 54.0 > max_y {
                    break;
                }
                let card_r = RectF::new(12.0, y, SIDEBAR_W - 12.0, y + 52.0);
                let selected = app.selected_name.as_deref() == Some(s.name.as_str());
                let hovered = app.hover_action == Some(HitAction::SelectSender(i));
                if selected {
                    app.d2d.fill_round_rect(card_r, 8.0, COL_NAV_ACTIVE);
                    app.d2d.fill_round_rect(
                        RectF::new(
                            card_r.left,
                            card_r.top + 12.0,
                            card_r.left + 2.5,
                            card_r.bottom - 12.0,
                        ),
                        1.5,
                        COL_ACCENT,
                    );
                } else if hovered {
                    app.d2d.fill_round_rect(card_r, 8.0, COL_WASH_HOVER);
                }

                app.d2d.draw_text(
                    &s.name,
                    RectF::new(24.0, y + 6.0, SIDEBAR_W - 76.0, y + 26.0),
                    if selected || hovered { COL_HI } else { COL_MID },
                    if selected {
                        &app.d2d.fonts.body_bold
                    } else {
                        &app.d2d.fonts.body
                    },
                    Align::Left,
                );

                let (proto_label, proto_bg, proto_fg) = match (s.protocol, s.also_spout2) {
                    (ProtocolKind::LaminarV1, true) => ("DUAL", COL_ACCENT_TINT, COL_ACCENT),
                    (ProtocolKind::LaminarV1, false) => ("LAM", COL_ACCENT_TINT, COL_ACCENT),
                    (ProtocolKind::Spout2, _) => ("SPOUT", COL_VIOLET_TINT, COL_VIOLET_TEXT),
                };
                app.d2d.draw_chip(
                    RectF::new(SIDEBAR_W - 68.0, y + 8.0, SIDEBAR_W - 20.0, y + 24.0),
                    proto_label,
                    proto_bg,
                    proto_fg,
                );

                let meta_line = if s.has_audio {
                    format!(
                        "{}×{} · {} · Audio",
                        s.width,
                        s.height,
                        dxgi_format_name(s.dxgi_format)
                    )
                } else {
                    format!(
                        "{}×{} · {}",
                        s.width,
                        s.height,
                        dxgi_format_name(s.dxgi_format)
                    )
                };
                app.d2d.draw_text(
                    &meta_line,
                    RectF::new(24.0, y + 26.0, SIDEBAR_W - 20.0, y + 46.0),
                    COL_LO,
                    &app.d2d.fonts.mono_small,
                    Align::Left,
                );
                app.hit_zones.push(HitZone {
                    rect: card_r,
                    action: HitAction::SelectSender(i),
                });
                y += 58.0;
            }
        }

        // Bottom sidebar CTAs + shortcut legend
        let test_r = RectF::new(14.0, ch - 110.0, SIDEBAR_W - 14.0, ch - 74.0);
        let test_on = app.test_sender.is_some();
        let t_hov = app.hover_action == Some(HitAction::ToggleTestCard);
        if test_on {
            app.d2d.fill_and_stroke_round_rect(
                test_r,
                8.0,
                if t_hov {
                    ui_d2d::rgba(0x9E, 0x0B, 0x1F, 0.34)
                } else {
                    COL_CRIMSON_TINT
                },
                COL_CRIMSON,
            );
            app.d2d.draw_text(
                "Stop Test Card",
                test_r,
                COL_EMBER,
                &app.d2d.fonts.button_bold,
                Align::Center,
            );
        } else {
            app.d2d.fill_round_rect(
                test_r,
                8.0,
                if t_hov { COL_ACCENT_HOVER } else { COL_ACCENT },
            );
            app.d2d.draw_text(
                "Start Test Card + Audio",
                test_r,
                COL_ACCENT_INK,
                &app.d2d.fonts.button_bold,
                Align::Center,
            );
        }
        app.hit_zones.push(HitZone {
            rect: test_r,
            action: HitAction::ToggleTestCard,
        });

        let clean_r = RectF::new(14.0, ch - 66.0, SIDEBAR_W - 14.0, ch - 32.0);
        let c_hov = app.hover_action == Some(HitAction::CleanOrphans);
        app.d2d.fill_and_stroke_round_rect(
            clean_r,
            8.0,
            if c_hov { COL_LIFT } else { COL_RAISED },
            COL_LINE_STRONG,
        );
        app.d2d.draw_text(
            "Clean Orphans",
            clean_r,
            if c_hov { COL_HI } else { COL_MID },
            &app.d2d.fonts.body,
            Align::Center,
        );
        app.hit_zones.push(HitZone {
            rect: clean_r,
            action: HitAction::CleanOrphans,
        });

        app.d2d.draw_text(
            "Space Test · C Grid · F5 Refresh",
            RectF::new(14.0, ch - 26.0, SIDEBAR_W - 14.0, ch - 8.0),
            COL_LO,
            &app.d2d.fonts.small,
            Align::Center,
        );

        // 3. Main `rounded-tl-2xl` Workspace Panel (COL_PANEL + COL_LINE border).
        let panel_r = RectF::new(SIDEBAR_W, TITLEBAR_H, cw, ch);
        app.d2d
            .draw_rounded_tl_panel(panel_r, PANEL_RADIUS, COL_PANEL, COL_LINE);

        // Top toolbar inside workspace panel (52 DIP).
        let tb_top = TITLEBAR_H;
        let tb_mid = tb_top + TOOLBAR_H * 0.5;
        let live_dot = if app.last_meta.is_some() {
            COL_EMERALD
        } else {
            COL_LO
        };
        app.d2d.fill_circle(SIDEBAR_W + 24.0, tb_mid, 4.0, live_dot);
        let status_title = match (&app.last_meta, &app.selected_name) {
            (Some(_), Some(name)) => format!("Live · {name}"),
            _ => "Standby · Waiting for sender".to_string(),
        };
        app.d2d.draw_text(
            &status_title,
            RectF::new(SIDEBAR_W + 38.0, tb_top, cw - 390.0, tb_top + TOOLBAR_H),
            if app.last_meta.is_some() {
                COL_HI
            } else {
                COL_MID
            },
            &app.d2d.fonts.body_bold,
            Align::Left,
        );

        if let Some(meta) = app.last_meta {
            let (tr_text, tr_bg, tr_fg) = match (meta.protocol, meta.cross_gpu_fallback) {
                (ProtocolKind::Spout2, _) => ("Spout2 Legacy", COL_VIOLET_TINT, COL_VIOLET_TEXT),
                (_, true) => ("Cross-GPU Mirror", COL_VIOLET_TINT, COL_VIOLET_TEXT),
                (_, false) => ("Zero-Copy NT", COL_ACCENT_TINT, COL_ACCENT),
            };
            app.d2d.draw_chip(
                RectF::new(cw - 404.0, tb_mid - 11.0, cw - 284.0, tb_mid + 11.0),
                tr_text,
                tr_bg,
                tr_fg,
            );
        }

        // Two PlexusOS 40x22 pill Switch toggles.
        let cb_lbl_r = RectF::new(cw - 270.0, tb_top, cw - 200.0, tb_top + TOOLBAR_H);
        let cb_hit_r = RectF::new(cw - 270.0, tb_mid - 15.0, cw - 154.0, tb_mid + 15.0);
        let cb_hov = app.hover_action == Some(HitAction::ToggleCheckerboard);
        app.d2d.draw_text(
            "Alpha Grid",
            cb_lbl_r,
            if app.checkerboard || cb_hov {
                COL_HI
            } else {
                COL_MID
            },
            &app.d2d.fonts.small,
            Align::Right,
        );
        app.d2d
            .draw_switch(cw - 194.0, tb_mid - 11.0, app.checkerboard, cb_hov);
        app.hit_zones.push(HitZone {
            rect: cb_hit_r,
            action: HitAction::ToggleCheckerboard,
        });

        let cg_lbl_r = RectF::new(cw - 140.0, tb_top, cw - 60.0, tb_top + TOOLBAR_H);
        let cg_hit_r = RectF::new(cw - 140.0, tb_mid - 15.0, cw - 14.0, tb_mid + 15.0);
        let cg_hov = app.hover_action == Some(HitAction::ToggleForceCrossGpu);
        app.d2d.draw_text(
            "Cross-GPU",
            cg_lbl_r,
            if app.force_cross_gpu || cg_hov {
                COL_HI
            } else {
                COL_MID
            },
            &app.d2d.fonts.small,
            Align::Right,
        );
        app.d2d
            .draw_switch(cw - 54.0, tb_mid - 11.0, app.force_cross_gpu, cg_hov);
        app.hit_zones.push(HitZone {
            rect: cg_hit_r,
            action: HitAction::ToggleForceCrossGpu,
        });

        // Subtle 1px border around child D3D11 SwapChain viewport.
        let vp = app.viewport_rect_dip();
        app.d2d.stroke_round_rect(
            RectF::new(vp.left - 1.0, vp.top - 1.0, vp.right + 1.0, vp.bottom + 1.0),
            2.0,
            COL_LINE,
            1.0,
        );

        // 4. Bottom Telemetry & Synced Audio Cards (12px radius, COL_WASH + COL_LINE).
        let by = ch - BOTTOM_H + 8.0;
        let card_b = ch - 14.0;
        let split_x = SIDEBAR_W + (cw - SIDEBAR_W) * 0.58;
        let tel_card = RectF::new(SIDEBAR_W + VIEWPORT_PAD, by, split_x - 6.0, card_b);
        let aud_card = RectF::new(split_x + 6.0, by, cw - VIEWPORT_PAD, card_b);
        app.d2d
            .fill_and_stroke_round_rect(tel_card, 12.0, COL_WASH, COL_LINE);
        app.d2d
            .fill_and_stroke_round_rect(aud_card, 12.0, COL_WASH, COL_LINE);

        let toast = app.active_toast().map(str::to_string);
        app.d2d.draw_text(
            toast.as_deref().unwrap_or("Stream & GPU Telemetry"),
            RectF::new(
                tel_card.left + 14.0,
                tel_card.top + 8.0,
                tel_card.right - 14.0,
                tel_card.top + 26.0,
            ),
            if toast.is_some() { COL_ACCENT } else { COL_MID },
            &app.d2d.fonts.section,
            Align::Left,
        );

        let (line1, line2) = if let Some(m) = app.last_meta {
            let alpha = match m.alpha_mode {
                AlphaMode::Premultiplied => "Premult",
                AlphaMode::Straight => "Straight",
                AlphaMode::Opaque => "Opaque",
            };
            let cs = match m.color_space {
                ColorSpace::Srgb => "sRGB",
                ColorSpace::LinearSrgb => "Linear",
                ColorSpace::Hdr10Pq => "HDR10 PQ",
                ColorSpace::HdrScRgb => "scRGB HDR",
            };
            (
                format!(
                    "{}×{}  ·  {}  ·  {}  ·  {}",
                    m.width,
                    m.height,
                    dxgi_format_name(m.dxgi_format),
                    alpha,
                    cs
                ),
                format!(
                    "{:5.1} FPS  ·  {:4.1} ms avg  ·  {:4.1} ms p99  ·  #{}",
                    app.telemetry.fps(),
                    app.telemetry.avg_ms(),
                    app.telemetry.p99_ms(),
                    m.frame_number
                ),
            )
        } else {
            (
                "No active video frame".to_string(),
                "Waiting for Laminar v1 or Spout2 stream...".to_string(),
            )
        };
        app.d2d.draw_text(
            &line1,
            RectF::new(
                tel_card.left + 14.0,
                tel_card.top + 26.0,
                tel_card.right - 14.0,
                tel_card.top + 44.0,
            ),
            COL_HI,
            &app.d2d.fonts.mono,
            Align::Left,
        );
        app.d2d.draw_text(
            &line2,
            RectF::new(
                tel_card.left + 14.0,
                tel_card.top + 44.0,
                tel_card.right - 14.0,
                tel_card.top + 62.0,
            ),
            COL_EMERALD,
            &app.d2d.fonts.mono,
            Align::Left,
        );

        let sp_r = RectF::new(
            tel_card.left + 14.0,
            tel_card.top + 66.0,
            tel_card.right - 14.0,
            tel_card.bottom - 24.0,
        );
        app.d2d.draw_sparkline(sp_r, app.telemetry.sparkline());

        app.d2d.draw_text(
            app.gpu_view.adapter_name(),
            RectF::new(
                tel_card.left + 14.0,
                tel_card.bottom - 22.0,
                tel_card.right - 14.0,
                tel_card.bottom - 5.0,
            ),
            COL_LO,
            &app.d2d.fonts.small,
            Align::Left,
        );

        // Synced Audio Meters card
        let aud_title = if app.meters.is_active() {
            format!(
                "Synced Audio  ·  {} kHz  ·  {} ({} ch)",
                app.meters.sample_rate() / 1000,
                channel_layout_label(app.meters.channel_count()),
                app.meters.channel_count()
            )
        } else {
            "Synced Audio  ·  No signal".to_string()
        };
        app.d2d.draw_text(
            &aud_title,
            RectF::new(
                aud_card.left + 14.0,
                aud_card.top + 8.0,
                aud_card.right - 14.0,
                aud_card.top + 26.0,
            ),
            COL_MID,
            &app.d2d.fonts.section,
            Align::Left,
        );

        let show_ch = if app.meters.channel_count() > 0 {
            app.meters.channel_count() as usize
        } else {
            2
        };
        let avail_h = (aud_card.height() - 36.0).max(20.0);
        let row_h = (avail_h / show_ch.max(1) as f32).clamp(10.0, 26.0);
        let bar_h = (row_h - 8.0).max(5.0);
        let bar_left = aud_card.left + 46.0;
        let bar_right = aud_card.right - 64.0;
        let bar_w = (bar_right - bar_left).max(20.0);

        for (c, label) in CHANNEL_LABELS.iter().take(show_ch).enumerate() {
            let ry = aud_card.top + 30.0 + c as f32 * row_h;
            let bar_y = ry + (row_h - bar_h) * 0.5;
            app.d2d.draw_text(
                label,
                RectF::new(aud_card.left + 14.0, ry, bar_left - 6.0, ry + row_h),
                COL_LO,
                &app.d2d.fonts.small,
                Align::Left,
            );

            let track = RectF::new(bar_left, bar_y, bar_right, bar_y + bar_h);
            app.d2d.fill_round_rect(track, bar_h * 0.5, COL_METER_TRACK);

            let rms_w = (app.meters.rms_norm(c) * bar_w).clamp(0.0, bar_w);
            if rms_w > 1.0 {
                let level_col = if app.meters.peak_norm(c) > 0.90 {
                    COL_EMBER
                } else if app.meters.peak_norm(c) > 0.72 {
                    COL_AMBER
                } else {
                    COL_EMERALD
                };
                app.d2d.fill_round_rect(
                    RectF::new(bar_left, bar_y, bar_left + rms_w, bar_y + bar_h),
                    bar_h * 0.5,
                    level_col,
                );
            }

            let hold = app.meters.hold_norm(c);
            if hold > 0.01 {
                let hx = bar_left + (hold * (bar_w - 2.0)).clamp(0.0, bar_w - 2.0);
                app.d2d.fill_round_rect(
                    RectF::new(hx, bar_y - 1.0, hx + 2.0, bar_y + bar_h + 1.0),
                    1.0,
                    COL_HI,
                );
            }

            let db = app.meters.peak_db(c);
            let db_txt = if app.meters.is_active() && db > -59.5 {
                format!("{db:>5.1}")
            } else {
                "-∞".to_string()
            };
            app.d2d.draw_text(
                &db_txt,
                RectF::new(bar_right + 6.0, ry, aud_card.right - 12.0, ry + row_h),
                COL_MID,
                &app.d2d.fonts.mono_small,
                Align::Right,
            );
        }

        app.d2d.end_draw();
    });

    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn view_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                if IsZoomed(hwnd).as_bool() {
                    let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                    if !params.is_null() {
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            (*params).rgrc[0] = mi.rcWork;
                        }
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let (scale, cw_dip, ch_dip) = APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    (app.dpi_scale(), app.client_w_dip(), app.client_h_dip())
                } else {
                    (1.0, 1240.0, 760.0)
                }
            });
            let x = pt.x as f32 / scale;
            let y = pt.y as f32 / scale;
            if !IsZoomed(hwnd).as_bool() {
                let b = RESIZE_BORDER;
                let left = x < b;
                let right = x >= cw_dip - b;
                let top = y < b;
                let bottom = y >= ch_dip - b;
                if top && left {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if top && right {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if bottom && left {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if bottom && right {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if left {
                    return LRESULT(HTLEFT as isize);
                }
                if right {
                    return LRESULT(HTRIGHT as isize);
                }
                if top {
                    return LRESULT(HTTOP as isize);
                }
                if bottom {
                    return LRESULT(HTBOTTOM as isize);
                }
            }
            if y < TITLEBAR_H {
                if x >= cw_dip - CAPTION_BTN_W * 3.0 {
                    return LRESULT(HTCLIENT as isize);
                }
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let scale =
                    APP.with(|cell| cell.borrow().as_ref().map(|a| a.dpi_scale()).unwrap_or(1.0));
                (*mmi).ptMinTrackSize.x = (920.0 * scale).round() as i32;
                (*mmi).ptMinTrackSize.y = (600.0 * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = lparam.0 as *const RECT;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.dpi = new_dpi.max(48.0);
                    app.d2d.set_dpi(app.dpi);
                }
            });
            if !suggested.is_null() {
                let r = *suggested;
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.layout_child_view();
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.client_w_px = w.max(1);
                    app.client_h_px = h.max(1);
                    app.layout_child_view();
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut changed = false;
            let mut hit = None;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        app.tracking_leave = true;
                    }
                    let scale = app.dpi_scale();
                    hit = hit_test(&app.hit_zones, px / scale, py / scale);
                    if hit != app.hover_action {
                        app.hover_action = hit;
                        changed = true;
                    }
                }
            });
            let cursor = LoadCursorW(
                HINSTANCE::default(),
                if hit.is_some() { IDC_HAND } else { IDC_ARROW },
            );
            if let Ok(c) = cursor {
                SetCursor(c);
            }
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            let mut changed = false;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.tracking_leave = false;
                    if app.hover_action.is_some() {
                        app.hover_action = None;
                        changed = true;
                    }
                }
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut act = None;
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    let scale = app.dpi_scale();
                    act = hit_test(&app.hit_zones, px / scale, py / scale);
                }
            });
            if let Some(a) = act {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.handle_action(a);
                    }
                });
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let act = if vk == VK_SPACE.0 {
                Some(HitAction::ToggleTestCard)
            } else if vk == VK_F5.0 {
                Some(HitAction::Refresh)
            } else if vk == b'C' as u16 {
                Some(HitAction::ToggleCheckerboard)
            } else {
                None
            };
            if let Some(a) = act {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.handle_action(a);
                    }
                });
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_ui(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            APP.with(|cell| {
                cell.borrow_mut().take();
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn parse_smoke_exit_ms() -> Option<u64> {
    let args: Vec<String> = std::env::args().collect();
    args.windows(2)
        .find(|w| w[0] == "--smoke-exit-ms")
        .and_then(|w| w[1].parse().ok())
}

fn main() {
    let smoke_exit_ms = parse_smoke_exit_ms();
    let started = Instant::now();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let (device, _ctx, _luid) =
        create_headless_d3d11_device().expect("Failed to initialize D3D11 device");
    let receiver =
        LaminarReceiver::with_device(device.clone()).expect("Failed to initialize LaminarReceiver");

    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let main_cls = wide("LaminarMonitorMainWnd");
        let view_cls = wide("LaminarMonitorGpuViewWnd");
        let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default();

        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(main_cls.as_ptr()),
            ..Default::default()
        });
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(view_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(view_cls.as_ptr()),
            ..Default::default()
        });

        let title = wide(&format!("Laminar Monitor v{APP_VERSION}"));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(main_cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            120,
            80,
            1240,
            760,
            HWND::default(),
            None,
            hinst,
            None,
        )
        .expect("CreateWindowExW failed");

        let dpi = (GetDpiForWindow(hwnd) as f32).max(96.0);
        let scale = dpi / 96.0;
        if (scale - 1.0).abs() > 0.01 {
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                (1240.0 * scale).round() as i32,
                (760.0 * scale).round() as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }

        // Win11 dark mode, rounded corners, subtle charcoal border, and frameless DWM shadow.
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let corner_pref: u32 = DWMWCP_ROUND.0 as u32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let border_col: u32 = 0x0026_2422; // subtle charcoal BGR
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_col as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        let mut cr = RECT::default();
        let _ = GetClientRect(hwnd, &mut cr);
        let cw_px = (cr.right - cr.left).max(1);
        let ch_px = (cr.bottom - cr.top).max(1);

        let vx = ((SIDEBAR_W + VIEWPORT_PAD) * scale).round() as i32;
        let vy = ((TITLEBAR_H + TOOLBAR_H) * scale).round() as i32;
        let vw = (cw_px - vx - (VIEWPORT_PAD * scale).round() as i32).max(1);
        let vh = (ch_px - vy - ((BOTTOM_H + 6.0) * scale).round() as i32).max(1);

        let view_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(view_cls.as_ptr()),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE,
            vx,
            vy,
            vw,
            vh,
            hwnd,
            None,
            hinst,
            None,
        )
        .expect("CreateWindowExW(view) failed");

        let _ = SetWindowPos(view_hwnd, HWND_TOP, vx, vy, vw, vh, SWP_NOZORDER);
        let gpu_view = GpuView::new(device, view_hwnd, vw as u32, vh as u32)
            .expect("Failed to initialize D3D11 SwapChain viewport");
        let d2d = D2dUi::new(dpi).expect("Failed to initialize Direct2D/DirectWrite UI");

        let mut state = AppState {
            hwnd,
            view_hwnd,
            gpu_view,
            d2d,
            receiver,
            streams: Vec::new(),
            selected_name: None,
            last_meta: None,
            telemetry: TelemetryTracker::new(),
            meters: AudioMeterBank::new(),
            audio_scratch: Vec::with_capacity(4096),
            checkerboard: true,
            force_cross_gpu: false,
            test_sender: None,
            toast_text: String::new(),
            toast_until: None,
            hit_zones: Vec::new(),
            hover_action: None,
            tracking_leave: false,
            last_discovery: Instant::now() - Duration::from_secs(5),
            last_tick: Instant::now(),
            dpi,
            client_w_px: cw_px,
            client_h_px: ch_px,
        };
        state.refresh_streams();
        APP.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });

        let mut msg = MSG::default();
        let mut last_ui_paint = Instant::now();
        loop {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.tick();
                }
            });
            if last_ui_paint.elapsed() >= Duration::from_millis(50) {
                last_ui_paint = Instant::now();
                let _ = InvalidateRect(hwnd, None, false);
            }
            if let Some(limit_ms) = smoke_exit_ms {
                if started.elapsed() >= Duration::from_millis(limit_ms) {
                    APP.with(|cell| {
                        cell.borrow_mut().take();
                    });
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(TIMER_TICK_MS / 2));
        }
    }
}
