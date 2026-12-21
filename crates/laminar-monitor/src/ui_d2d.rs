//! Pure-Rust Direct2D + DirectWrite renderer styled after the PlexusOS "Smoke" design system.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;

pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub const fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    rgba(r, g, b, 1.0)
}

// Exact PlexusOS "Smoke" design tokens (Y:\New_PlexusOS\packages\ui\src\tokens.css).
pub const COL_INK: D2D1_COLOR_F = rgb(0x0B, 0x0C, 0x0E);
pub const COL_PANEL: D2D1_COLOR_F = rgb(0x11, 0x12, 0x15);
pub const COL_RAISED: D2D1_COLOR_F = rgb(0x17, 0x18, 0x1C);
pub const COL_LIFT: D2D1_COLOR_F = rgb(0x1E, 0x20, 0x24);

pub const COL_WASH: D2D1_COLOR_F = rgba(255, 255, 255, 0.028);
pub const COL_WASH_HOVER: D2D1_COLOR_F = rgba(255, 255, 255, 0.05);
pub const COL_NAV_ACTIVE: D2D1_COLOR_F = rgba(255, 255, 255, 0.07);
pub const COL_CAPTION_HOVER: D2D1_COLOR_F = rgba(255, 255, 255, 0.08);
pub const COL_LINE: D2D1_COLOR_F = rgba(255, 255, 255, 0.065);
pub const COL_LINE_STRONG: D2D1_COLOR_F = rgba(255, 255, 255, 0.13);
pub const COL_METER_TRACK: D2D1_COLOR_F = rgba(0, 0, 0, 0.35);

pub const COL_HI: D2D1_COLOR_F = rgb(0xEC, 0xED, 0xEF);
pub const COL_MID: D2D1_COLOR_F = rgb(0xA4, 0xA7, 0xAE);
pub const COL_LO: D2D1_COLOR_F = rgb(0x7C, 0x80, 0x88);

pub const COL_ACCENT: D2D1_COLOR_F = rgb(0x3C, 0xA0, 0xFF);
pub const COL_ACCENT_HOVER: D2D1_COLOR_F = rgb(0x5C, 0xB0, 0xFF);
pub const COL_ACCENT_INK: D2D1_COLOR_F = rgb(0x06, 0x12, 0x1F);
pub const COL_ACCENT_TINT: D2D1_COLOR_F = rgba(0x3C, 0xA0, 0xFF, 0.12);

pub const COL_VIOLET_TEXT: D2D1_COLOR_F = rgb(0xB9, 0x78, 0xFF);
pub const COL_VIOLET_TINT: D2D1_COLOR_F = rgba(0xA0, 0x3C, 0xFF, 0.20);

pub const COL_CRIMSON: D2D1_COLOR_F = rgb(0x9E, 0x0B, 0x1F);
pub const COL_CRIMSON_TINT: D2D1_COLOR_F = rgba(0x9E, 0x0B, 0x1F, 0.22);
pub const COL_EMBER: D2D1_COLOR_F = rgb(0xF0, 0x56, 0x6B);

pub const COL_EMERALD: D2D1_COLOR_F = rgb(0x34, 0xD3, 0x99);
pub const COL_AMBER: D2D1_COLOR_F = rgb(0xF0, 0xB3, 0x5A);

#[derive(Clone, Copy, Debug, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    fn as_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct TextFormats {
    pub title_bar: IDWriteTextFormat,
    pub section: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub body_bold: IDWriteTextFormat,
    pub button_bold: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub mono: IDWriteTextFormat,
    pub mono_small: IDWriteTextFormat,
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn make_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    let fam_w = wide(family);
    let loc_w = wide("en-US");
    unsafe {
        let fmt = dwrite.CreateTextFormat(
            PCWSTR(fam_w.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(loc_w.as_ptr()),
        )?;
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let _ = fmt.SetTrimming(&trimming, Some(&sign));
        }
        Ok(fmt)
    }
}

impl TextFormats {
    fn create(dwrite: &IDWriteFactory) -> Result<Self> {
        let ui = "Segoe UI Variable Text";
        let mono = "Cascadia Mono";
        Ok(Self {
            title_bar: make_format(dwrite, ui, 13.0, DWRITE_FONT_WEIGHT_MEDIUM)?,
            section: make_format(dwrite, ui, 12.0, DWRITE_FONT_WEIGHT_MEDIUM)?,
            body: make_format(dwrite, ui, 13.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            body_bold: make_format(dwrite, ui, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            button_bold: make_format(dwrite, ui, 13.0, DWRITE_FONT_WEIGHT_BOLD)?,
            small: make_format(dwrite, ui, 11.5, DWRITE_FONT_WEIGHT_MEDIUM)?,
            mono: make_format(dwrite, mono, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            mono_small: make_format(dwrite, mono, 11.0, DWRITE_FONT_WEIGHT_NORMAL)?,
        })
    }
}

pub struct D2dUi {
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    round_stroke: Option<ID2D1StrokeStyle>,
    pub fonts: TextFormats,
    dpi: f32,
}

impl D2dUi {
    pub fn new(dpi: f32) -> Result<Self> {
        let factory: ID2D1Factory = unsafe {
            D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )?
        };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let fonts = TextFormats::create(&dwrite)?;
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let round_stroke = unsafe { factory.CreateStrokeStyle(&stroke_props, None).ok() };
        Ok(Self {
            factory,
            rt: None,
            brush: None,
            round_stroke,
            fonts,
            dpi,
        })
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        self.dpi = dpi;
        if let Some(ref rt) = self.rt {
            unsafe {
                rt.SetDpi(dpi, dpi);
            }
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, width_px: u32, height_px: u32) -> Result<()> {
        if let Some(ref rt) = self.rt {
            let sz = D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            };
            unsafe {
                let _ = rt.Resize(&sz);
                rt.SetDpi(self.dpi, self.dpi);
            }
            return Ok(());
        }

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_UNKNOWN,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi,
            dpiY: self.dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        let rt = unsafe {
            self.factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)?
        };
        let brush = unsafe { rt.CreateSolidColorBrush(&COL_HI, None)? };
        self.rt = Some(rt);
        self.brush = Some(brush);
        Ok(())
    }

    pub fn begin_draw(&self) -> bool {
        if let Some(ref rt) = self.rt {
            unsafe {
                rt.BeginDraw();
                rt.Clear(Some(&COL_INK));
            }
            true
        } else {
            false
        }
    }

    pub fn end_draw(&mut self) {
        let mut recreate = false;
        if let Some(ref rt) = self.rt {
            if let Err(e) = unsafe { rt.EndDraw(None, None) } {
                if e.code() == D2DERR_RECREATE_TARGET {
                    recreate = true;
                }
            }
        }
        if recreate {
            self.brush = None;
            self.rt = None;
        }
    }

    fn set_color(
        &self,
        col: D2D1_COLOR_F,
    ) -> Option<(&ID2D1HwndRenderTarget, &ID2D1SolidColorBrush)> {
        let rt = self.rt.as_ref()?;
        let brush = self.brush.as_ref()?;
        unsafe {
            brush.SetColor(&col);
        }
        Some((rt, brush))
    }

    pub fn fill_rect(&self, rect: RectF, col: D2D1_COLOR_F) {
        if let Some((rt, brush)) = self.set_color(col) {
            unsafe {
                rt.FillRectangle(&rect.as_d2d(), brush);
            }
        }
    }

    pub fn fill_round_rect(&self, rect: RectF, radius: f32, col: D2D1_COLOR_F) {
        if let Some((rt, brush)) = self.set_color(col) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.as_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                rt.FillRoundedRectangle(&rr, brush);
            }
        }
    }

    pub fn stroke_round_rect(&self, rect: RectF, radius: f32, col: D2D1_COLOR_F, width: f32) {
        if let Some((rt, brush)) = self.set_color(col) {
            let inset = width * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rect.left + inset,
                    top: rect.top + inset,
                    right: rect.right - inset,
                    bottom: rect.bottom - inset,
                },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                rt.DrawRoundedRectangle(&rr, brush, width, None);
            }
        }
    }

    pub fn fill_and_stroke_round_rect(
        &self,
        rect: RectF,
        radius: f32,
        fill: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
    ) {
        self.fill_round_rect(rect, radius, fill);
        self.stroke_round_rect(rect, radius, border, 1.0);
    }

    pub fn draw_line(&self, p0: (f32, f32), p1: (f32, f32), col: D2D1_COLOR_F, width: f32) {
        if let Some((rt, brush)) = self.set_color(col) {
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: p0.0, y: p0.1 },
                    D2D_POINT_2F { x: p1.0, y: p1.1 },
                    brush,
                    width,
                    self.round_stroke.as_ref(),
                );
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, col: D2D1_COLOR_F) {
        if let Some((rt, brush)) = self.set_color(col) {
            let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                rt.FillEllipse(&ellipse, brush);
            }
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        rect: RectF,
        col: D2D1_COLOR_F,
        fmt: &IDWriteTextFormat,
        align: Align,
    ) {
        let Some((rt, brush)) = self.set_color(col) else {
            return;
        };
        let utf16: Vec<u16> = OsStr::new(text).encode_wide().collect();
        let dwrite_align = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let _ = fmt.SetTextAlignment(dwrite_align);
            rt.DrawText(
                &utf16,
                fmt,
                &rect.as_d2d(),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }

    /// PlexusOS signature `rounded-tl-2xl` main workspace panel with top+left hairline border.
    pub fn draw_rounded_tl_panel(
        &self,
        rect: RectF,
        radius: f32,
        fill: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
    ) {
        let Some(ref rt) = self.rt else {
            return;
        };
        let Some(ref brush) = self.brush else {
            return;
        };
        let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
        unsafe {
            if let Ok(geom) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(
                        D2D_POINT_2F {
                            x: rect.left,
                            y: rect.bottom,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top + r,
                    });
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F {
                            x: rect.left + r,
                            y: rect.top,
                        },
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: rect.right,
                        y: rect.top,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: rect.right,
                        y: rect.bottom,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok() {
                        brush.SetColor(&fill);
                        rt.FillGeometry(&geom, brush, None);
                    }
                }
            }
            // Crisp 1px top + left hairline edge (offset by 0.5 DIP for sharp rendering).
            let ox = rect.left + 0.5;
            let oy = rect.top + 0.5;
            if let Ok(edge) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = edge.Open() {
                    sink.BeginFigure(
                        D2D_POINT_2F {
                            x: ox,
                            y: rect.bottom,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddLine(D2D_POINT_2F { x: ox, y: oy + r });
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: D2D_POINT_2F { x: ox + r, y: oy },
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: rect.right,
                        y: oy,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        brush.SetColor(&border);
                        rt.DrawGeometry(&edge, brush, 1.0, None);
                    }
                }
            }
        }
    }

    /// Two interlocked open-gap frames from `Y:\New_PlexusOS\packages\ui\src\shell.tsx`.
    pub fn draw_plexus_mark(&self, x: f32, y: f32, size: f32) {
        let Some(ref rt) = self.rt else {
            return;
        };
        let Some(ref brush) = self.brush else {
            return;
        };
        let s = size / 24.0;
        let pt = |px: f32, py: f32| D2D_POINT_2F {
            x: x + px * s,
            y: y + py * s,
        };
        let r = 3.5 * s;
        let sw = 2.2 * s;
        unsafe {
            // Ivory upper-left interlocked frame: M15.5 12 V6.5 A3.5 3.5 0 0 0 12 3 H6.5 A3.5 3.5 0 0 0 3 6.5 V12 A3.5 3.5 0 0 0 5.4 15.3
            if let Ok(g1) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = g1.Open() {
                    sink.BeginFigure(pt(15.5, 12.0), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(pt(15.5, 6.5));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(12.0, 3.0),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(pt(6.5, 3.0));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(3.0, 6.5),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(pt(3.0, 12.0));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(5.4, 15.3),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        brush.SetColor(&COL_HI);
                        rt.DrawGeometry(&g1, brush, sw, self.round_stroke.as_ref());
                    }
                }
            }
            // Blue lower-right interlocked frame: M8.5 12 V17.5 A3.5 3.5 0 0 0 12 21 H17.5 A3.5 3.5 0 0 0 21 17.5 V12 A3.5 3.5 0 0 0 18.6 8.7
            if let Ok(g2) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = g2.Open() {
                    sink.BeginFigure(pt(8.5, 12.0), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(pt(8.5, 17.5));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(12.0, 21.0),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(pt(17.5, 21.0));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(21.0, 17.5),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(pt(21.0, 12.0));
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(18.6, 8.7),
                        size: D2D_SIZE_F {
                            width: r,
                            height: r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        brush.SetColor(&COL_ACCENT);
                        rt.DrawGeometry(&g2, brush, sw, self.round_stroke.as_ref());
                    }
                }
            }
        }
    }

    /// Win11 46x40 caption button icons (minimize, maximize/restore, close with crimson hover).
    pub fn draw_caption_icons(
        &self,
        min_r: RectF,
        max_r: RectF,
        close_r: RectF,
        is_maximized: bool,
        hover_idx: Option<u8>,
    ) {
        let min_hov = hover_idx == Some(0);
        if min_hov {
            self.fill_rect(min_r, COL_CAPTION_HOVER);
        }
        let mcx = (min_r.left + min_r.right) * 0.5;
        let mcy = (min_r.top + min_r.bottom) * 0.5;
        self.draw_line(
            (mcx - 5.0, mcy),
            (mcx + 5.0, mcy),
            if min_hov { COL_HI } else { COL_MID },
            1.1,
        );

        let max_hov = hover_idx == Some(1);
        if max_hov {
            self.fill_rect(max_r, COL_CAPTION_HOVER);
        }
        let xcx = (max_r.left + max_r.right) * 0.5;
        let xcy = (max_r.top + max_r.bottom) * 0.5;
        let max_col = if max_hov { COL_HI } else { COL_MID };
        if is_maximized {
            self.stroke_round_rect(
                RectF::new(xcx - 2.5, xcy - 5.0, xcx + 5.5, xcy + 3.0),
                1.0,
                max_col,
                1.1,
            );
            self.fill_rect(
                RectF::new(xcx - 5.0, xcy - 3.0, xcx + 3.0, xcy + 5.0),
                if max_hov {
                    rgba(0x22, 0x23, 0x27, 1.0)
                } else {
                    COL_INK
                },
            );
            self.stroke_round_rect(
                RectF::new(xcx - 5.0, xcy - 3.0, xcx + 3.0, xcy + 5.0),
                1.0,
                max_col,
                1.1,
            );
        } else {
            self.stroke_round_rect(
                RectF::new(xcx - 4.8, xcy - 4.8, xcx + 4.8, xcy + 4.8),
                1.0,
                max_col,
                1.1,
            );
        }

        let cls_hov = hover_idx == Some(2);
        if cls_hov {
            self.fill_rect(close_r, COL_CRIMSON);
        }
        let ccx = (close_r.left + close_r.right) * 0.5;
        let ccy = (close_r.top + close_r.bottom) * 0.5;
        let cls_col = if cls_hov { COL_HI } else { COL_MID };
        self.draw_line(
            (ccx - 4.5, ccy - 4.5),
            (ccx + 4.5, ccy + 4.5),
            cls_col,
            1.15,
        );
        self.draw_line(
            (ccx + 4.5, ccy - 4.5),
            (ccx - 4.5, ccy + 4.5),
            cls_col,
            1.15,
        );
    }

    /// Exact 40x22 pill Switch from `Y:\New_PlexusOS\packages\ui\src\controls.tsx`.
    pub fn draw_switch(&self, x: f32, y: f32, on: bool, hovered: bool) {
        let track = RectF::new(x, y, x + 40.0, y + 22.0);
        if on {
            let bg = if hovered {
                COL_ACCENT_HOVER
            } else {
                COL_ACCENT
            };
            self.fill_round_rect(track, 11.0, bg);
            self.fill_circle(x + 29.0, y + 11.0, 7.0, COL_ACCENT_INK);
        } else {
            let bg = if hovered { COL_LIFT } else { COL_RAISED };
            self.fill_and_stroke_round_rect(track, 11.0, bg, COL_LINE_STRONG);
            self.fill_circle(
                x + 11.0,
                y + 11.0,
                7.0,
                if hovered { COL_HI } else { COL_MID },
            );
        }
    }

    /// Compact 6px-radius PlexusOS Chip badge.
    pub fn draw_chip(&self, rect: RectF, text: &str, fill: D2D1_COLOR_F, fg: D2D1_COLOR_F) {
        self.fill_round_rect(rect, 6.0, fill);
        self.draw_text(text, rect, fg, &self.fonts.small, Align::Center);
    }

    /// Anti-aliased 60-sample frame-time sparkline with soft `#3CA0FF` area fill.
    pub fn draw_sparkline(&self, rect: RectF, samples: &[f64]) {
        self.fill_round_rect(rect, 6.0, COL_METER_TRACK);
        if samples.len() < 2 {
            return;
        }
        let Some(ref rt) = self.rt else {
            return;
        };
        let Some(ref brush) = self.brush else {
            return;
        };

        let max_ms = samples.iter().copied().fold(20.0f64, f64::max).max(16.7);
        let pad_x = 4.0;
        let pad_y = 4.0;
        let sw = (rect.width() - pad_x * 2.0).max(1.0);
        let sh = (rect.height() - pad_y * 2.0).max(1.0);
        let base_y = rect.bottom - pad_y;
        let denom = (samples.len() - 1) as f32;

        let pts: Vec<D2D_POINT_2F> = samples
            .iter()
            .enumerate()
            .map(|(i, &ms)| {
                let px = rect.left + pad_x + (i as f32 / denom) * sw;
                let frac = (ms / max_ms).clamp(0.0, 1.0) as f32;
                let py = base_y - frac * sh;
                D2D_POINT_2F { x: px, y: py }
            })
            .collect();

        unsafe {
            // Subtle area fill under curve
            if let Ok(area) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = area.Open() {
                    sink.BeginFigure(
                        D2D_POINT_2F {
                            x: pts[0].x,
                            y: base_y,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    for &p in &pts {
                        sink.AddLine(p);
                    }
                    sink.AddLine(D2D_POINT_2F {
                        x: pts[pts.len() - 1].x,
                        y: base_y,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok() {
                        brush.SetColor(&COL_ACCENT_TINT);
                        rt.FillGeometry(&area, brush, None);
                    }
                }
            }
            // Crisp anti-aliased curve stroke
            if let Ok(line) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = line.Open() {
                    sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
                    for &p in &pts[1..] {
                        sink.AddLine(p);
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        brush.SetColor(&COL_ACCENT);
                        rt.DrawGeometry(&line, brush, 1.8, self.round_stroke.as_ref());
                    }
                }
            }
        }
    }
}
