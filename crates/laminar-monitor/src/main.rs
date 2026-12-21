#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Laminar Monitor — standalone zero-dependency Windows D3D11 GPU & audio stream inspector.

mod gpu_view;
mod test_sender;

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
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    InvalidateRect, LineTo, MoveToEx, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DEFAULT_QUALITY, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
    FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F5, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, LoadCursorW, MoveWindow,
    PeekMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetWindowPos, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, HWND_TOP, IDC_ARROW, IDC_HAND, MSG, PM_REMOVE, SWP_NOZORDER,
    WINDOW_EX_STYLE, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const SIDEBAR_W: i32 = 270;
const TOOLBAR_H: i32 = 52;
const BOTTOM_H: i32 = 138;
const TIMER_TICK_MS: u64 = 16;

// Plexus Forge palette (BGR COLORREF helper).
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}
const COL_BG: COLORREF = rgb(11, 15, 20); // #0B0F14
const COL_CARD: COLORREF = rgb(18, 24, 33); // #121821
const COL_CARD_ALT: COLORREF = rgb(22, 30, 41); // #161E29
const COL_CARD_SEL: COLORREF = rgb(16, 40, 66); // #102842
const COL_BORDER: COLORREF = rgb(31, 41, 56); // #1F2938
const COL_ACCENT: COLORREF = rgb(60, 160, 255); // #3CA0FF
const COL_EMERALD: COLORREF = rgb(78, 214, 167); // #4ED6A7
const COL_AMBER: COLORREF = rgb(240, 179, 90); // #F0B35A
const COL_RED: COLORREF = rgb(240, 90, 110); // #F05A6E
const COL_TEXT: COLORREF = rgb(232, 239, 247); // #E8EFF7
const COL_MUTED: COLORREF = rgb(141, 155, 176); // #8D9BB0
const COL_FAINT: COLORREF = rgb(95, 110, 132); // #5F6E84
const COL_METER_BG: COLORREF = rgb(12, 17, 24);

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitAction {
    SelectSender(usize),
    Refresh,
    ToggleTestCard,
    CleanOrphans,
    ToggleCheckerboard,
    ToggleForceCrossGpu,
}

#[derive(Clone, Copy)]
struct HitZone {
    rect: RECT,
    action: HitAction,
}

struct Fonts {
    title: windows::Win32::Graphics::Gdi::HFONT,
    body: windows::Win32::Graphics::Gdi::HFONT,
    body_bold: windows::Win32::Graphics::Gdi::HFONT,
    small: windows::Win32::Graphics::Gdi::HFONT,
    mono: windows::Win32::Graphics::Gdi::HFONT,
}

impl Fonts {
    fn create() -> Self {
        unsafe {
            let make = |height: i32, weight: i32, face: &str| {
                let name = wide(face);
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    DEFAULT_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(name.as_ptr()),
                )
            };
            Self {
                title: make(-16, FW_BOLD.0 as i32, "Segoe UI"),
                body: make(-13, FW_NORMAL.0 as i32, "Segoe UI"),
                body_bold: make(-13, FW_SEMIBOLD.0 as i32, "Segoe UI"),
                small: make(-11, FW_NORMAL.0 as i32, "Segoe UI"),
                mono: make(-12, FW_NORMAL.0 as i32, "Consolas"),
            }
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [self.title, self.body, self.body_bold, self.small, self.mono] {
                let _ = DeleteObject(f);
            }
        }
    }
}

struct AppState {
    hwnd: HWND,
    view_hwnd: HWND,
    gpu_view: GpuView,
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
    last_discovery: Instant,
    last_tick: Instant,
    fonts: Fonts,
    client_w: i32,
    client_h: i32,
}

impl AppState {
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

    fn layout_child_view(&mut self) {
        let vx = SIDEBAR_W + 14;
        let vy = TOOLBAR_H + 10;
        let vw = (self.client_w - SIDEBAR_W - 28).max(1);
        let vh = (self.client_h - TOOLBAR_H - BOTTOM_H - 20).max(1);
        unsafe {
            let _ = MoveWindow(self.view_hwnd, vx, vy, vw, vh, true);
        }
        self.gpu_view.resize(vw as u32, vh as u32);
    }

    fn handle_action(&mut self, action: HitAction) {
        match action {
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

fn fill_solid(hdc: HDC, r: RECT, col: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(col);
        FillRect(hdc, &r, br);
        let _ = DeleteObject(br);
    }
}

fn draw_round_card(hdc: HDC, r: RECT, fill: COLORREF, border: COLORREF, radius: i32) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(br);
        let _ = DeleteObject(pen);
    }
}

fn draw_text(
    hdc: HDC,
    text: &str,
    mut r: RECT,
    col: COLORREF,
    font: windows::Win32::Graphics::Gdi::HFONT,
    flags: u32,
) {
    unsafe {
        SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, col);
        let mut buf = wide(text);
        let len = (buf.len() - 1) as i32;
        let _ = DrawTextW(
            hdc,
            &mut buf[..len as usize],
            &mut r,
            windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(flags | DT_NOPREFIX.0),
        );
    }
}

fn draw_dot(hdc: HDC, cx: i32, cy: i32, radius: i32, col: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(col);
        let pen = CreatePen(PS_SOLID, 1, col);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        let _ = Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(br);
        let _ = DeleteObject(pen);
    }
}

fn paint_ui(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    APP.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(app) = borrow.as_mut() else {
            return;
        };
        let cw = app.client_w.max(1);
        let ch = app.client_h.max(1);

        unsafe {
            let mem_dc = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, cw, ch);
            let old_bmp = SelectObject(mem_dc, bmp);

            fill_solid(
                mem_dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: cw,
                    bottom: ch,
                },
                COL_BG,
            );

            app.hit_zones.clear();

            // Sidebar background card
            let sb = RECT {
                left: 0,
                top: 0,
                right: SIDEBAR_W,
                bottom: ch,
            };
            fill_solid(mem_dc, sb, COL_CARD);
            fill_solid(
                mem_dc,
                RECT {
                    left: SIDEBAR_W - 1,
                    top: 0,
                    right: SIDEBAR_W,
                    bottom: ch,
                },
                COL_BORDER,
            );

            // Brand header
            draw_text(
                mem_dc,
                "LAMINAR MONITOR",
                RECT {
                    left: 16,
                    top: 14,
                    right: 204,
                    bottom: 36,
                },
                COL_TEXT,
                app.fonts.title,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            let ver_rect = RECT {
                left: 206,
                top: 16,
                right: 254,
                bottom: 34,
            };
            draw_round_card(mem_dc, ver_rect, COL_CARD_SEL, COL_ACCENT, 8);
            draw_text(
                mem_dc,
                "v1.2.0",
                ver_rect,
                COL_ACCENT,
                app.fonts.small,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            draw_text(
                mem_dc,
                "Plexus Forge · GPU & Audio Inspector",
                RECT {
                    left: 16,
                    top: 36,
                    right: SIDEBAR_W - 16,
                    bottom: 52,
                },
                COL_MUTED,
                app.fonts.small,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            fill_solid(
                mem_dc,
                RECT {
                    left: 16,
                    top: 60,
                    right: SIDEBAR_W - 16,
                    bottom: 61,
                },
                COL_BORDER,
            );

            // Senders section header + Refresh button
            draw_text(
                mem_dc,
                &format!("ACTIVE SENDERS ({})", app.streams.len()),
                RECT {
                    left: 16,
                    top: 72,
                    right: 192,
                    bottom: 92,
                },
                COL_MUTED,
                app.fonts.small,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            let refresh_r = RECT {
                left: SIDEBAR_W - 76,
                top: 70,
                right: SIDEBAR_W - 16,
                bottom: 92,
            };
            let rf_hov = app.hover_action == Some(HitAction::Refresh);
            draw_round_card(
                mem_dc,
                refresh_r,
                if rf_hov { COL_CARD_ALT } else { COL_BG },
                if rf_hov { COL_ACCENT } else { COL_BORDER },
                8,
            );
            draw_text(
                mem_dc,
                "Refresh",
                refresh_r,
                if rf_hov { COL_TEXT } else { COL_MUTED },
                app.fonts.small,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            app.hit_zones.push(HitZone {
                rect: refresh_r,
                action: HitAction::Refresh,
            });

            // Sender cards
            let mut y = 102;
            let max_y = ch - 128;
            if app.streams.is_empty() {
                draw_round_card(
                    mem_dc,
                    RECT {
                        left: 14,
                        top: y,
                        right: SIDEBAR_W - 14,
                        bottom: y + 66,
                    },
                    COL_BG,
                    COL_BORDER,
                    10,
                );
                draw_text(
                    mem_dc,
                    "No senders detected.",
                    RECT {
                        left: 24,
                        top: y + 12,
                        right: SIDEBAR_W - 24,
                        bottom: y + 32,
                    },
                    COL_MUTED,
                    app.fonts.body_bold,
                    DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                );
                draw_text(
                    mem_dc,
                    "Click Start Test Card below or launch OBS.",
                    RECT {
                        left: 24,
                        top: y + 34,
                        right: SIDEBAR_W - 24,
                        bottom: y + 54,
                    },
                    COL_FAINT,
                    app.fonts.small,
                    DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                );
            } else {
                for (i, s) in app.streams.iter().enumerate() {
                    if y + 60 > max_y {
                        break;
                    }
                    let card_r = RECT {
                        left: 14,
                        top: y,
                        right: SIDEBAR_W - 14,
                        bottom: y + 56,
                    };
                    let selected = app.selected_name.as_deref() == Some(s.name.as_str());
                    let hovered = app.hover_action == Some(HitAction::SelectSender(i));
                    draw_round_card(
                        mem_dc,
                        card_r,
                        if selected {
                            COL_CARD_SEL
                        } else if hovered {
                            COL_CARD_ALT
                        } else {
                            COL_BG
                        },
                        if selected {
                            COL_ACCENT
                        } else if hovered {
                            COL_FAINT
                        } else {
                            COL_BORDER
                        },
                        10,
                    );
                    draw_text(
                        mem_dc,
                        &s.name,
                        RECT {
                            left: 24,
                            top: y + 7,
                            right: SIDEBAR_W - 82,
                            bottom: y + 27,
                        },
                        if selected {
                            COL_TEXT
                        } else {
                            rgb(210, 220, 232)
                        },
                        app.fonts.body_bold,
                        DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
                    );
                    let proto_label = match (s.protocol, s.also_spout2) {
                        (ProtocolKind::LaminarV1, true) => "DUAL",
                        (ProtocolKind::LaminarV1, false) => "LAMINAR",
                        (ProtocolKind::Spout2, _) => "SPOUT2",
                    };
                    let proto_col = match s.protocol {
                        ProtocolKind::LaminarV1 => COL_ACCENT,
                        ProtocolKind::Spout2 => COL_AMBER,
                    };
                    let badge_r = RECT {
                        left: SIDEBAR_W - 76,
                        top: y + 9,
                        right: SIDEBAR_W - 22,
                        bottom: y + 25,
                    };
                    draw_round_card(mem_dc, badge_r, COL_CARD, proto_col, 6);
                    draw_text(
                        mem_dc,
                        proto_label,
                        badge_r,
                        proto_col,
                        app.fonts.small,
                        DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                    );
                    let meta_line = if s.has_audio {
                        format!(
                            "{}x{} · {} · AUDIO",
                            s.width,
                            s.height,
                            dxgi_format_name(s.dxgi_format)
                        )
                    } else {
                        format!(
                            "{}x{} · {}",
                            s.width,
                            s.height,
                            dxgi_format_name(s.dxgi_format)
                        )
                    };
                    draw_text(
                        mem_dc,
                        &meta_line,
                        RECT {
                            left: 24,
                            top: y + 29,
                            right: SIDEBAR_W - 22,
                            bottom: y + 48,
                        },
                        COL_MUTED,
                        app.fonts.small,
                        DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
                    );
                    app.hit_zones.push(HitZone {
                        rect: card_r,
                        action: HitAction::SelectSender(i),
                    });
                    y += 64;
                }
            }

            // Bottom sidebar action buttons
            let test_r = RECT {
                left: 14,
                top: ch - 96,
                right: SIDEBAR_W - 14,
                bottom: ch - 58,
            };
            let test_on = app.test_sender.is_some();
            let t_hov = app.hover_action == Some(HitAction::ToggleTestCard);
            draw_round_card(
                mem_dc,
                test_r,
                if test_on {
                    rgb(56, 36, 20)
                } else if t_hov {
                    rgb(44, 138, 224)
                } else {
                    COL_ACCENT
                },
                if test_on { COL_AMBER } else { COL_ACCENT },
                10,
            );
            draw_text(
                mem_dc,
                if test_on {
                    "Stop Test Card"
                } else {
                    "Start Test Card + Audio"
                },
                test_r,
                if test_on { COL_AMBER } else { rgb(8, 16, 26) },
                app.fonts.body_bold,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            app.hit_zones.push(HitZone {
                rect: test_r,
                action: HitAction::ToggleTestCard,
            });

            let clean_r = RECT {
                left: 14,
                top: ch - 50,
                right: SIDEBAR_W - 14,
                bottom: ch - 16,
            };
            let c_hov = app.hover_action == Some(HitAction::CleanOrphans);
            draw_round_card(
                mem_dc,
                clean_r,
                if c_hov { COL_CARD_ALT } else { COL_BG },
                if c_hov { COL_ACCENT } else { COL_BORDER },
                10,
            );
            draw_text(
                mem_dc,
                "Clean Orphans",
                clean_r,
                if c_hov { COL_TEXT } else { COL_MUTED },
                app.fonts.body,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            app.hit_zones.push(HitZone {
                rect: clean_r,
                action: HitAction::CleanOrphans,
            });

            // Top toolbar
            fill_solid(
                mem_dc,
                RECT {
                    left: SIDEBAR_W,
                    top: 0,
                    right: cw,
                    bottom: TOOLBAR_H,
                },
                COL_CARD,
            );
            fill_solid(
                mem_dc,
                RECT {
                    left: SIDEBAR_W,
                    top: TOOLBAR_H - 1,
                    right: cw,
                    bottom: TOOLBAR_H,
                },
                COL_BORDER,
            );

            let live_dot = if app.last_meta.is_some() {
                COL_EMERALD
            } else {
                COL_FAINT
            };
            draw_dot(mem_dc, SIDEBAR_W + 24, 26, 5, live_dot);
            let status_title = match (&app.last_meta, &app.selected_name) {
                (Some(_), Some(name)) => format!("LIVE · {name}"),
                _ => "STANDBY · Waiting for sender".to_string(),
            };
            draw_text(
                mem_dc,
                &status_title,
                RECT {
                    left: SIDEBAR_W + 38,
                    top: 10,
                    right: cw - 360,
                    bottom: 42,
                },
                if app.last_meta.is_some() {
                    COL_TEXT
                } else {
                    COL_MUTED
                },
                app.fonts.body_bold,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
            );

            // Transport badge + toggle buttons
            if let Some(meta) = app.last_meta {
                let (tr_text, tr_col) = match (meta.protocol, meta.cross_gpu_fallback) {
                    (ProtocolKind::Spout2, _) => ("Spout2 Legacy", COL_AMBER),
                    (_, true) => ("Cross-GPU Mirror", COL_AMBER),
                    (_, false) => ("Zero-Copy NT", COL_EMERALD),
                };
                let tr_r = RECT {
                    left: cw - 388,
                    top: 13,
                    right: cw - 270,
                    bottom: 39,
                };
                draw_round_card(mem_dc, tr_r, COL_BG, tr_col, 8);
                draw_text(
                    mem_dc,
                    tr_text,
                    tr_r,
                    tr_col,
                    app.fonts.small,
                    DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                );
            }

            let cb_r = RECT {
                left: cw - 258,
                top: 13,
                right: cw - 144,
                bottom: 39,
            };
            draw_round_card(
                mem_dc,
                cb_r,
                if app.checkerboard {
                    COL_CARD_SEL
                } else {
                    COL_BG
                },
                if app.checkerboard {
                    COL_ACCENT
                } else {
                    COL_BORDER
                },
                8,
            );
            draw_text(
                mem_dc,
                if app.checkerboard {
                    "Alpha Grid: ON"
                } else {
                    "Alpha Grid: OFF"
                },
                cb_r,
                if app.checkerboard {
                    COL_ACCENT
                } else {
                    COL_MUTED
                },
                app.fonts.small,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            app.hit_zones.push(HitZone {
                rect: cb_r,
                action: HitAction::ToggleCheckerboard,
            });

            let cg_r = RECT {
                left: cw - 134,
                top: 13,
                right: cw - 14,
                bottom: 39,
            };
            draw_round_card(
                mem_dc,
                cg_r,
                if app.force_cross_gpu {
                    rgb(56, 36, 20)
                } else {
                    COL_BG
                },
                if app.force_cross_gpu {
                    COL_AMBER
                } else {
                    COL_BORDER
                },
                8,
            );
            draw_text(
                mem_dc,
                if app.force_cross_gpu {
                    "Cross-GPU: ON"
                } else {
                    "Force Cross-GPU"
                },
                cg_r,
                if app.force_cross_gpu {
                    COL_AMBER
                } else {
                    COL_MUTED
                },
                app.fonts.small,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
            );
            app.hit_zones.push(HitZone {
                rect: cg_r,
                action: HitAction::ToggleForceCrossGpu,
            });

            // Viewport frame border
            let vp_frame = RECT {
                left: SIDEBAR_W + 13,
                top: TOOLBAR_H + 9,
                right: cw - 13,
                bottom: ch - BOTTOM_H - 9,
            };
            draw_round_card(mem_dc, vp_frame, COL_BG, COL_BORDER, 2);

            // Bottom telemetry strip
            let by = ch - BOTTOM_H;
            let split_x = SIDEBAR_W + ((cw - SIDEBAR_W) * 58) / 100;
            let tel_card = RECT {
                left: SIDEBAR_W + 14,
                top: by + 6,
                right: split_x - 6,
                bottom: ch - 12,
            };
            let aud_card = RECT {
                left: split_x + 6,
                top: by + 6,
                right: cw - 14,
                bottom: ch - 12,
            };
            draw_round_card(mem_dc, tel_card, COL_CARD, COL_BORDER, 10);
            draw_round_card(mem_dc, aud_card, COL_CARD, COL_BORDER, 10);

            // Telemetry card content
            draw_text(
                mem_dc,
                if let Some(toast) = app.active_toast() {
                    toast
                } else {
                    "STREAM & GPU TELEMETRY"
                },
                RECT {
                    left: tel_card.left + 14,
                    top: tel_card.top + 8,
                    right: tel_card.right - 14,
                    bottom: tel_card.top + 26,
                },
                if app.active_toast().is_some() {
                    COL_ACCENT
                } else {
                    COL_MUTED
                },
                app.fonts.small,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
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
                        "{}x{}  ·  {}  ·  {}  ·  {}",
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
            draw_text(
                mem_dc,
                &line1,
                RECT {
                    left: tel_card.left + 14,
                    top: tel_card.top + 28,
                    right: tel_card.right - 14,
                    bottom: tel_card.top + 48,
                },
                COL_TEXT,
                app.fonts.mono,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
            );
            draw_text(
                mem_dc,
                &line2,
                RECT {
                    left: tel_card.left + 14,
                    top: tel_card.top + 48,
                    right: tel_card.right - 14,
                    bottom: tel_card.top + 66,
                },
                COL_EMERALD,
                app.fonts.mono,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
            );
            draw_text(
                mem_dc,
                app.gpu_view.adapter_name(),
                RECT {
                    left: tel_card.left + 14,
                    top: tel_card.bottom - 22,
                    right: tel_card.right - 14,
                    bottom: tel_card.bottom - 6,
                },
                COL_FAINT,
                app.fonts.small,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
            );

            // 60-sample frame-time sparkline
            let sp_r = RECT {
                left: tel_card.left + 14,
                top: tel_card.top + 70,
                right: tel_card.right - 14,
                bottom: tel_card.bottom - 26,
            };
            fill_solid(mem_dc, sp_r, COL_METER_BG);
            let spark = app.telemetry.sparkline();
            if spark.len() >= 2 {
                let max_ms = spark.iter().copied().fold(20.0f64, f64::max).max(16.7);
                let pen = CreatePen(PS_SOLID, 2, COL_ACCENT);
                let old_pen = SelectObject(mem_dc, pen);
                let sw = (sp_r.right - sp_r.left - 4).max(1) as f64;
                let sh = (sp_r.bottom - sp_r.top - 4).max(1) as f64;
                for (i, &ms) in spark.iter().enumerate() {
                    let px = sp_r.left + 2 + ((i as f64 / (spark.len() - 1) as f64) * sw) as i32;
                    let frac = (ms / max_ms).clamp(0.0, 1.0);
                    let py = sp_r.bottom - 2 - (frac * sh) as i32;
                    if i == 0 {
                        let _ = MoveToEx(mem_dc, px, py, None);
                    } else {
                        let _ = LineTo(mem_dc, px, py);
                    }
                }
                SelectObject(mem_dc, old_pen);
                let _ = DeleteObject(pen);
            }

            // Synced Audio Meters card
            let aud_title = if app.meters.is_active() {
                format!(
                    "SYNCED AUDIO  ·  {} kHz  ·  {} ({} ch)",
                    app.meters.sample_rate() / 1000,
                    channel_layout_label(app.meters.channel_count()),
                    app.meters.channel_count()
                )
            } else {
                "SYNCED AUDIO  ·  No signal".to_string()
            };
            draw_text(
                mem_dc,
                &aud_title,
                RECT {
                    left: aud_card.left + 14,
                    top: aud_card.top + 8,
                    right: aud_card.right - 14,
                    bottom: aud_card.top + 26,
                },
                COL_MUTED,
                app.fonts.small,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0,
            );

            let show_ch = if app.meters.channel_count() > 0 {
                app.meters.channel_count() as usize
            } else {
                2
            };
            let avail_h = (aud_card.bottom - aud_card.top - 36).max(20);
            let row_h = (avail_h / show_ch.max(1) as i32).clamp(10, 26);
            let bar_h = (row_h - 6).max(6);
            let bar_left = aud_card.left + 46;
            let bar_right = aud_card.right - 66;
            let bar_w = (bar_right - bar_left).max(20);

            for (c, label) in CHANNEL_LABELS.iter().take(show_ch).enumerate() {
                let ry = aud_card.top + 30 + (c as i32) * row_h;
                draw_text(
                    mem_dc,
                    label,
                    RECT {
                        left: aud_card.left + 14,
                        top: ry,
                        right: bar_left - 6,
                        bottom: ry + bar_h + 2,
                    },
                    COL_MUTED,
                    app.fonts.small,
                    DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                );
                let bg_r = RECT {
                    left: bar_left,
                    top: ry + 2,
                    right: bar_right,
                    bottom: ry + 2 + bar_h,
                };
                fill_solid(mem_dc, bg_r, COL_METER_BG);

                let rms_px =
                    ((app.meters.rms_norm(c) * bar_w as f32).round() as i32).clamp(0, bar_w);
                if rms_px > 0 {
                    let level_col = if app.meters.peak_norm(c) > 0.90 {
                        COL_RED
                    } else if app.meters.peak_norm(c) > 0.72 {
                        COL_AMBER
                    } else {
                        COL_EMERALD
                    };
                    fill_solid(
                        mem_dc,
                        RECT {
                            left: bar_left,
                            top: ry + 2,
                            right: bar_left + rms_px,
                            bottom: ry + 2 + bar_h,
                        },
                        level_col,
                    );
                }
                let hold = app.meters.hold_norm(c);
                if hold > 0.01 {
                    let hx =
                        bar_left + ((hold * (bar_w - 2) as f32).round() as i32).clamp(0, bar_w - 2);
                    fill_solid(
                        mem_dc,
                        RECT {
                            left: hx,
                            top: ry + 1,
                            right: hx + 2,
                            bottom: ry + 3 + bar_h,
                        },
                        COL_TEXT,
                    );
                }
                let db = app.meters.peak_db(c);
                let db_txt = if app.meters.is_active() && db > -59.5 {
                    format!("{db:>5.1}")
                } else {
                    "  -∞ ".to_string()
                };
                draw_text(
                    mem_dc,
                    &db_txt,
                    RECT {
                        left: bar_right + 6,
                        top: ry,
                        right: aud_card.right - 10,
                        bottom: ry + bar_h + 2,
                    },
                    COL_MUTED,
                    app.fonts.mono,
                    DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0,
                );
            }

            let _ = BitBlt(hdc, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
        }
    });
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

fn hit_test(zones: &[HitZone], x: i32, y: i32) -> Option<HitAction> {
    for z in zones {
        if x >= z.rect.left && x < z.rect.right && y >= z.rect.top && y < z.rect.bottom {
            return Some(z.action);
        }
    }
    None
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
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO;
            if !mmi.is_null() {
                (*mmi).ptMinTrackSize.x = 920;
                (*mmi).ptMinTrackSize.y = 600;
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.client_w = w.max(1);
                    app.client_h = h.max(1);
                    app.layout_child_view();
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut changed = false;
            let mut hit = None;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    hit = hit_test(&app.hit_zones, x, y);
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
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut act = None;
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    act = hit_test(&app.hit_zones, x, y);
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

        let title = wide("Laminar Monitor v1.2.0 — Plexus Forge");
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

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let mut cr = RECT::default();
        let _ = GetClientRect(hwnd, &mut cr);
        let cw = (cr.right - cr.left).max(1);
        let ch = (cr.bottom - cr.top).max(1);
        let vx = SIDEBAR_W + 14;
        let vy = TOOLBAR_H + 10;
        let vw = (cw - SIDEBAR_W - 28).max(1);
        let vh = (ch - TOOLBAR_H - BOTTOM_H - 20).max(1);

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

        let mut state = AppState {
            hwnd,
            view_hwnd,
            gpu_view,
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
            last_discovery: Instant::now() - Duration::from_secs(5),
            last_tick: Instant::now(),
            fonts: Fonts::create(),
            client_w: cw,
            client_h: ch,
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
