//! Direct2D + DirectWrite software renderer into a 32-bit premultiplied-alpha DIBSection.
//! Presents to a WS_EX_LAYERED window via UpdateLayeredWindow for ultra-low RAM and zero flicker.

use std::f32::consts::PI;
use std::mem::size_of;
use std::ptr::null_mut;

use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BLACK,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_EXTRA_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
use windows_numerics::{Matrix3x2, Vector2};

use crate::lunar::FullDateInfo;
use crate::metrics::{format_gb, format_speed, SystemStats, HISTORY_LEN};

pub const CARD_W: f32 = 368.0;
pub const PAD_X: f32 = 12.0;
pub const PAD_TOP: f32 = 8.0;
pub const PAD_BOTTOM: f32 = 16.0;
pub const WIN_W: f32 = CARD_W + PAD_X * 2.0; // 392 DIP

pub const PILL_EXPANDED_H: f32 = 44.0;
pub const PILL_COLLAPSED_H: f32 = 66.0;
pub const PILL_CARD_GAP: f32 = 10.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct DipRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl DipRect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }

    fn rr(&self, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.d2d(),
            radiusX: r,
            radiusY: r,
        }
    }
}

pub struct UiState {
    pub expanded: bool,
    pub expand_t: f32,
    pub disp_cpu: f32,
    pub disp_temp: f32,
    pub disp_ram: f32,
    pub disp_disks: Vec<f32>,
    pub hover_pill: bool,
    pub hover_collapse: bool,
    pub peeking: bool,
    pub pill_rect: DipRect,
    pub card_rect: DipRect,
    pub card_header_rect: DipRect,
    pub collapse_btn_rect: DipRect,
}

impl UiState {
    pub fn new() -> Self {
        Self {
            expanded: true,
            expand_t: 1.0,
            disp_cpu: 0.0,
            disp_temp: 0.0,
            disp_ram: 0.0,
            disp_disks: Vec::new(),
            hover_pill: false,
            hover_collapse: false,
            peeking: false,
            pill_rect: DipRect::default(),
            card_rect: DipRect::default(),
            card_header_rect: DipRect::default(),
            collapse_btn_rect: DipRect::default(),
        }
    }

    pub fn card_height(&self, n_disks: usize) -> f32 {
        let rows = n_disks.clamp(1, 4) as f32;
        // top/bottom inner pad(14*2) + header(22) + gauges(114) + ram(52) + ssd(28 + 21*rows) + net(68) + cal(116) + 5 gaps(10*5)
        28.0 + 22.0 + 114.0 + 52.0 + (28.0 + 21.0 * rows) + 68.0 + 116.0 + 50.0
    }

    pub fn total_logical_height(&self, n_disks: usize) -> f32 {
        let eased = ease_out_cubic(self.expand_t);
        let pill_h = lerp(PILL_COLLAPSED_H, PILL_EXPANDED_H, eased);
        let full_card_h = self.card_height(n_disks);
        let card_vis_h = full_card_h * eased;
        let gap = if eased > 0.01 { PILL_CARD_GAP * eased } else { 0.0 };
        PAD_TOP + pill_h + gap + card_vis_h + PAD_BOTTOM
    }

    /// Advances smooth animation one 16ms frame. Returns `true` if another frame is needed.
    pub fn step_animation(&mut self, stats: &SystemStats) -> bool {
        let mut active = false;

        let target_t = if self.expanded { 1.0 } else { 0.0 };
        let dt = target_t - self.expand_t;
        if dt.abs() > 0.008 {
            self.expand_t = (self.expand_t + if self.expanded { 0.14 } else { -0.16 }).clamp(0.0, 1.0);
            active = true;
        } else {
            self.expand_t = target_t;
        }

        if ease_toward(&mut self.disp_cpu, stats.cpu_usage, 0.24) {
            active = true;
        }
        if let Some(t) = stats.cpu_temp {
            if self.disp_temp <= 1.0 {
                self.disp_temp = t;
            } else if ease_toward(&mut self.disp_temp, t, 0.22) {
                active = true;
            }
        }
        if ease_toward(&mut self.disp_ram, stats.ram_percent, 0.24) {
            active = true;
        }

        if self.disp_disks.len() != stats.disks.len() {
            self.disp_disks = stats.disks.iter().map(|d| d.usage_percent).collect();
        } else {
            for (cur, tgt) in self.disp_disks.iter_mut().zip(stats.disks.iter()) {
                if ease_toward(cur, tgt.usage_percent, 0.24) {
                    active = true;
                }
            }
        }

        active
    }
}

#[inline]
fn ease_toward(cur: &mut f32, target: f32, factor: f32) -> bool {
    let diff = target - *cur;
    if diff.abs() < 0.15 {
        *cur = target;
        false
    } else {
        *cur += diff * factor;
        true
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[inline]
const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn level_color(pct: f32) -> D2D1_COLOR_F {
    if pct >= 90.0 {
        rgba(248, 113, 113, 1.0) // Red #f87171
    } else if pct >= 75.0 {
        rgba(251, 191, 36, 1.0) // Amber #fbbf24
    } else {
        rgba(0, 229, 255, 1.0) // Cyan #00e5ff
    }
}

fn temp_color(temp: f32) -> D2D1_COLOR_F {
    if temp >= 80.0 {
        rgba(248, 113, 113, 1.0)
    } else if temp >= 65.0 {
        rgba(251, 191, 36, 1.0)
    } else {
        rgba(0, 229, 255, 1.0)
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub struct Renderer {
    d2d: ID2D1Factory,
    #[allow(dead_code)]
    dwrite: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    round_stroke: ID2D1StrokeStyle,

    fmt_label_xs: IDWriteTextFormat,
    fmt_label_sm: IDWriteTextFormat,
    fmt_pill_val: IDWriteTextFormat,
    fmt_pill_date: IDWriteTextFormat,
    fmt_pill_date_r: IDWriteTextFormat,
    fmt_gauge_num: IDWriteTextFormat,
    fmt_gauge_sub: IDWriteTextFormat,
    fmt_mono_r: IDWriteTextFormat,
    fmt_mono_l: IDWriteTextFormat,
    fmt_cal_week: IDWriteTextFormat,
    fmt_cal_day: IDWriteTextFormat,
    fmt_cal_lunar_title: IDWriteTextFormat,
    fmt_cal_sub: IDWriteTextFormat,
    fmt_cal_sub_c: IDWriteTextFormat,
    fmt_btn: IDWriteTextFormat,

    mem_dc: HDC,
    dib: HBITMAP,
    old_bmp: HGDIOBJ,
    buf_w: i32,
    buf_h: i32,
    current_dpi: f32,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = d2d.CreateDCRenderTarget(&rt_props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: Default::default(),
                dashOffset: 0.0,
            };
            let round_stroke = d2d.CreateStrokeStyle(&stroke_props, None)?;

            let ui_font = w!("Segoe UI");
            let mono_font = w!("Cascadia Mono");

            let make_fmt = |font: PCWSTR,
                            weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                            size: f32,
                            h_align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                            v_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT|
             -> windows::core::Result<IDWriteTextFormat> {
                let fmt = dwrite.CreateTextFormat(
                    font,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("vi-VN"),
                )?;
                fmt.SetTextAlignment(h_align)?;
                fmt.SetParagraphAlignment(v_align)?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(fmt)
            };

            let fmt_label_xs = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                8.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            )?;
            let fmt_label_sm = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_BOLD,
                10.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_pill_val = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_BOLD,
                11.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            )?;
            let fmt_pill_date = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_pill_date_r = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_gauge_num = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_EXTRA_BOLD,
                22.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_gauge_sub = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_mono_r = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_mono_l = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_cal_week = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_BOLD,
                10.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_cal_day = make_fmt(
                mono_font,
                DWRITE_FONT_WEIGHT_BLACK,
                34.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_cal_lunar_title = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_EXTRA_BOLD,
                14.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_cal_sub = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_REGULAR,
                9.8,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_cal_sub_c = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_MEDIUM,
                9.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;
            let fmt_btn = make_fmt(
                ui_font,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                9.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            )?;

            let mem_dc = CreateCompatibleDC(None);

            Ok(Self {
                d2d,
                dwrite,
                rt,
                round_stroke,
                fmt_label_xs,
                fmt_label_sm,
                fmt_pill_val,
                fmt_pill_date,
                fmt_pill_date_r,
                fmt_gauge_num,
                fmt_gauge_sub,
                fmt_mono_r,
                fmt_mono_l,
                fmt_cal_week,
                fmt_cal_day,
                fmt_cal_lunar_title,
                fmt_cal_sub,
                fmt_cal_sub_c,
                fmt_btn,
                mem_dc,
                dib: HBITMAP::default(),
                old_bmp: HGDIOBJ::default(),
                buf_w: 0,
                buf_h: 0,
                current_dpi: 96.0,
            })
        }
    }

    fn ensure_buffer(&mut self, px_w: i32, px_h: i32) {
        if self.buf_w == px_w && self.buf_h == px_h && !self.dib.is_invalid() {
            return;
        }
        unsafe {
            if !self.dib.is_invalid() {
                SelectObject(self.mem_dc, self.old_bmp);
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px_w,
                    biHeight: -px_h, // Top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits = null_mut();
            if let Ok(bmp) = CreateDIBSection(Some(self.mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                self.old_bmp = SelectObject(self.mem_dc, bmp.into());
                self.dib = bmp;
                self.buf_w = px_w;
                self.buf_h = px_h;
            }
        }
    }

    fn brush(&self, color: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&color, None).ok() }
    }

    fn draw_text(&self, text: &str, fmt: &IDWriteTextFormat, rect: DipRect, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            let wide = to_wide(text);
            let r = rect.d2d();
            let base: ID2D1Brush = b.into();
            unsafe {
                self.rt.DrawText(
                    &wide,
                    fmt,
                    &r,
                    &base,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }
        }
    }

    fn fill_linear_h(&self, rect: DipRect, radius: f32, c0: D2D1_COLOR_F, c1: D2D1_COLOR_F) {
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: c0 },
            D2D1_GRADIENT_STOP { position: 1.0, color: c1 },
        ];
        unsafe {
            if let Ok(sc) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: rect.x, Y: rect.y },
                    endPoint: Vector2 { X: rect.x + rect.w, Y: rect.y },
                };
                if let Ok(grad) = self.rt.CreateLinearGradientBrush(&props, None, &sc) {
                    let rr = rect.rr(radius);
                    let base: ID2D1Brush = grad.into();
                    self.rt.FillRoundedRectangle(&rr, &base);
                }
            }
        }
    }

    fn fill_linear_v(&self, rect: DipRect, radius: f32, c0: D2D1_COLOR_F, c1: D2D1_COLOR_F) {
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: c0 },
            D2D1_GRADIENT_STOP { position: 1.0, color: c1 },
        ];
        unsafe {
            if let Ok(sc) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: rect.x, Y: rect.y },
                    endPoint: Vector2 { X: rect.x, Y: rect.y + rect.h },
                };
                if let Ok(grad) = self.rt.CreateLinearGradientBrush(&props, None, &sc) {
                    let rr = rect.rr(radius);
                    let base: ID2D1Brush = grad.into();
                    self.rt.FillRoundedRectangle(&rr, &base);
                }
            }
        }
    }

    fn draw_glass_container(&self, rect: DipRect, radius: f32, hovered: bool) {
        // Multi-pass soft drop shadow
        for (expand, dy, alpha) in [(5.0f32, 4.0f32, 0.10f32), (3.0, 2.5, 0.18), (1.5, 1.5, 0.28)] {
            if let Some(sb) = self.brush(rgba(0, 0, 0, alpha)) {
                let sr = DipRect {
                    x: rect.x - expand,
                    y: rect.y + dy - expand * 0.4,
                    w: rect.w + expand * 2.0,
                    h: rect.h + expand * 1.5,
                };
                unsafe { self.rt.FillRoundedRectangle(&sr.rr(radius + expand), &sb) };
            }
        }

        // Frosted deep-navy gradient surface
        self.fill_linear_v(rect, radius, rgba(13, 27, 42, 0.90), rgba(7, 15, 27, 0.94));

        // Subtle inner highlight rim
        let inner = DipRect {
            x: rect.x + 1.0,
            y: rect.y + 1.0,
            w: rect.w - 2.0,
            h: rect.h - 2.0,
        };
        if let Some(hb) = self.brush(rgba(255, 255, 255, 0.08)) {
            unsafe { self.rt.DrawRoundedRectangle(&inner.rr((radius - 1.0).max(2.0)), &hb, 1.0, None) };
        }

        // Cyan neon border
        let border_col = if hovered {
            rgba(56, 189, 248, 0.65)
        } else {
            rgba(56, 189, 248, 0.32)
        };
        if let Some(bb) = self.brush(border_col) {
            unsafe { self.rt.DrawRoundedRectangle(&rect.rr(radius), &bb, 1.15, None) };
        }
    }

    fn draw_subcard(&self, rect: DipRect, radius: f32, border_col: D2D1_COLOR_F) {
        if let Some(bg) = self.brush(rgba(8, 17, 28, 0.68)) {
            unsafe { self.rt.FillRoundedRectangle(&rect.rr(radius), &bg) };
        }
        if let Some(bd) = self.brush(border_col) {
            unsafe { self.rt.DrawRoundedRectangle(&rect.rr(radius), &bd, 1.0, None) };
        }
    }

    fn draw_arc_gauge(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        fraction: f32,
        color: D2D1_COLOR_F,
        title: &str,
        main_val: &str,
        sub_val: Option<(&str, D2D1_COLOR_F)>,
    ) {
        let frac = fraction.clamp(0.0, 1.0);
        let track_col = rgba(255, 255, 255, 0.07);

        let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        if let Some(tb) = self.brush(track_col) {
            unsafe { self.rt.DrawEllipse(&ellipse, &tb, 6.5, None) };
        }

        if frac >= 0.995 {
            for (w, a) in [(13.5f32, 0.11f32), (9.5, 0.22), (6.5, 1.0)] {
                let mut c = color;
                c.a = a;
                if let Some(b) = self.brush(c) {
                    unsafe { self.rt.DrawEllipse(&ellipse, &b, w, None) };
                }
            }
        } else if frac > 0.005 {
            unsafe {
                if let Ok(geo) = self.d2d.CreatePathGeometry() {
                    if let Ok(sink) = geo.Open() {
                        let start_angle = -PI / 2.0;
                        let sweep = frac * 2.0 * PI;
                        let end_angle = start_angle + sweep;

                        let sx = cx + radius * start_angle.cos();
                        let sy = cy + radius * start_angle.sin();
                        let ex = cx + radius * end_angle.cos();
                        let ey = cy + radius * end_angle.sin();

                        sink.BeginFigure(Vector2 { X: sx, Y: sy }, D2D1_FIGURE_BEGIN_HOLLOW);
                        let arc = D2D1_ARC_SEGMENT {
                            point: Vector2 { X: ex, Y: ey },
                            size: D2D_SIZE_F {
                                width: radius,
                                height: radius,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: if frac > 0.5 {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        };
                        sink.AddArc(&arc);
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();

                        for (w, a) in [(13.5f32, 0.11f32), (9.5, 0.22), (6.5, 1.0)] {
                            let mut c = color;
                            c.a = a;
                            if let Some(b) = self.brush(c) {
                                self.rt.DrawGeometry(&geo, &b, w, &self.round_stroke);
                            }
                        }
                    }
                }
            }
        }

        // Inner typography
        self.draw_text(
            title,
            &self.fmt_cal_week,
            DipRect {
                x: cx - 40.0,
                y: cy - 30.0,
                w: 80.0,
                h: 14.0,
            },
            rgba(148, 163, 184, 1.0),
        );

        let num_y = if sub_val.is_some() { cy - 15.0 } else { cy - 11.0 };
        self.draw_text(
            main_val,
            &self.fmt_gauge_num,
            DipRect {
                x: cx - 44.0,
                y: num_y,
                w: 88.0,
                h: 28.0,
            },
            rgba(255, 255, 255, 1.0),
        );

        if let Some((sub, sub_col)) = sub_val {
            self.draw_text(
                sub,
                &self.fmt_gauge_sub,
                DipRect {
                    x: cx - 40.0,
                    y: cy + 16.0,
                    w: 80.0,
                    h: 14.0,
                },
                sub_col,
            );
        }
    }

    fn draw_sparkline(&self, rect: DipRect, history: &[f64; HISTORY_LEN]) {
        if rect.w <= 4.0 || rect.h <= 4.0 {
            return;
        }
        let max_val = history
            .iter()
            .copied()
            .fold(64.0 * 1024.0, f64::max) as f32;
        let step = rect.w / (HISTORY_LEN - 1) as f32;

        let pts: Vec<Vector2> = history
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = rect.x + i as f32 * step;
                let norm = (v as f32 / max_val).clamp(0.0, 1.0);
                let y = rect.y + rect.h - 2.0 - norm * (rect.h - 5.0);
                Vector2 { X: x, Y: y }
            })
            .collect();

        unsafe {
            // Area gradient fill
            if let Ok(area_geo) = self.d2d.CreatePathGeometry() {
                if let Ok(sink) = area_geo.Open() {
                    sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
                    for p in &pts[1..] {
                        sink.AddLine(*p);
                    }
                    sink.AddLine(Vector2 {
                        X: rect.x + rect.w,
                        Y: rect.y + rect.h,
                    });
                    sink.AddLine(Vector2 {
                        X: rect.x,
                        Y: rect.y + rect.h,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();

                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(0, 229, 255, 0.34),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(0, 229, 255, 0.0),
                        },
                    ];
                    if let Ok(sc) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: Vector2 { X: rect.x, Y: rect.y },
                            endPoint: Vector2 { X: rect.x, Y: rect.y + rect.h },
                        };
                        if let Ok(grad) = self.rt.CreateLinearGradientBrush(&props, None, &sc) {
                            let base: ID2D1Brush = grad.into();
                            self.rt.FillGeometry(&area_geo, &base, None);
                        }
                    }
                }
            }

            // Crisp top stroke
            if let Ok(line_geo) = self.d2d.CreatePathGeometry() {
                if let Ok(sink) = line_geo.Open() {
                    sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
                    for p in &pts[1..] {
                        sink.AddLine(*p);
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();

                    if let Some(lb) = self.brush(rgba(0, 229, 255, 0.95)) {
                        self.rt.DrawGeometry(&line_geo, &lb, 1.5, &self.round_stroke);
                    }
                }
            }
        }
    }

    fn draw_thermometer_icon(&self, x: f32, y: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            unsafe {
                self.rt.DrawLine(
                    Vector2 { X: x + 5.0, Y: y + 1.5 },
                    Vector2 { X: x + 5.0, Y: y + 9.0 },
                    &b,
                    2.0,
                    &self.round_stroke,
                );
                let bulb = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: Vector2 { X: x + 5.0, Y: y + 10.5 },
                    radiusX: 2.6,
                    radiusY: 2.6,
                };
                self.rt.FillEllipse(&bulb, &b);
            }
        }
    }

    fn draw_signal_icon(&self, x: f32, y: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            unsafe {
                let dot = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: Vector2 { X: x + 7.0, Y: y + 11.5 },
                    radiusX: 1.3,
                    radiusY: 1.3,
                };
                self.rt.FillEllipse(&dot, &b);
                for r in [4.2f32, 7.6] {
                    if let Ok(geo) = self.d2d.CreatePathGeometry() {
                        if let Ok(sink) = geo.Open() {
                            let sx = x + 7.0 - r * 0.72;
                            let sy = y + 11.5 - r * 0.68;
                            let ex = x + 7.0 + r * 0.72;
                            sink.BeginFigure(Vector2 { X: sx, Y: sy }, D2D1_FIGURE_BEGIN_HOLLOW);
                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                point: Vector2 { X: ex, Y: sy },
                                size: D2D_SIZE_F { width: r, height: r },
                                rotationAngle: 0.0,
                                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                arcSize: D2D1_ARC_SIZE_SMALL,
                            });
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            let _ = sink.Close();
                            self.rt.DrawGeometry(&geo, &b, 1.35, &self.round_stroke);
                        }
                    }
                }
            }
        }
    }

    fn draw_chevron(&self, cx: f32, cy: f32, rot_deg: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            unsafe {
                let rad = rot_deg * PI / 180.0;
                let (s, c) = (rad.sin(), rad.cos());
                let rot = |dx: f32, dy: f32| Vector2 {
                    X: cx + dx * c - dy * s,
                    Y: cy + dx * s + dy * c,
                };
                self.rt
                    .DrawLine(rot(-3.5, -1.6), rot(0.0, 2.0), &b, 1.8, &self.round_stroke);
                self.rt
                    .DrawLine(rot(0.0, 2.0), rot(3.5, -1.6), &b, 1.8, &self.round_stroke);
            }
        }
    }

    fn draw_chip_icon(&self, x: f32, y: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            let body = DipRect {
                x: x + 1.5,
                y: y + 2.5,
                w: 11.0,
                h: 8.0,
            };
            unsafe {
                self.rt.DrawRoundedRectangle(&body.rr(2.0), &b, 1.3, None);
                for px in [x + 4.0, x + 7.0, x + 10.0] {
                    self.rt.DrawLine(
                        Vector2 { X: px, Y: y + 0.5 },
                        Vector2 { X: px, Y: y + 2.5 },
                        &b,
                        1.2,
                        None,
                    );
                    self.rt.DrawLine(
                        Vector2 { X: px, Y: y + 10.5 },
                        Vector2 { X: px, Y: y + 12.5 },
                        &b,
                        1.2,
                        None,
                    );
                }
            }
        }
    }

    fn draw_drive_icon(&self, x: f32, y: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            let body = DipRect {
                x: x + 1.5,
                y: y + 2.0,
                w: 11.0,
                h: 9.0,
            };
            unsafe {
                self.rt.DrawRoundedRectangle(&body.rr(2.0), &b, 1.3, None);
                self.rt.DrawLine(
                    Vector2 { X: x + 1.5, Y: y + 7.5 },
                    Vector2 { X: x + 12.5, Y: y + 7.5 },
                    &b,
                    1.1,
                    None,
                );
                self.rt.FillEllipse(
                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                        point: Vector2 { X: x + 10.0, Y: y + 9.2 },
                        radiusX: 0.9,
                        radiusY: 0.9,
                    },
                    &b,
                );
            }
        }
    }

    fn draw_calendar_icon(&self, x: f32, y: f32, col: D2D1_COLOR_F) {
        if let Some(b) = self.brush(col) {
            let body = DipRect {
                x: x + 1.5,
                y: y + 2.5,
                w: 10.5,
                h: 9.5,
            };
            unsafe {
                self.rt.DrawRoundedRectangle(&body.rr(2.0), &b, 1.25, None);
                self.rt.DrawLine(
                    Vector2 { X: x + 1.5, Y: y + 5.8 },
                    Vector2 { X: x + 12.0, Y: y + 5.8 },
                    &b,
                    1.1,
                    None,
                );
                self.rt.DrawLine(
                    Vector2 { X: x + 4.3, Y: y + 1.0 },
                    Vector2 { X: x + 4.3, Y: y + 3.4 },
                    &b,
                    1.2,
                    &self.round_stroke,
                );
                self.rt.DrawLine(
                    Vector2 { X: x + 9.2, Y: y + 1.0 },
                    Vector2 { X: x + 9.2, Y: y + 3.4 },
                    &b,
                    1.2,
                    &self.round_stroke,
                );
            }
        }
    }

    pub fn render(
        &mut self,
        hwnd: HWND,
        win_x: i32,
        win_y: i32,
        scale: f32,
        ui: &mut UiState,
        stats: &SystemStats,
        date: &FullDateInfo,
    ) {
        let logical_h = ui.total_logical_height(stats.disks.len());
        let px_w = (WIN_W * scale).ceil() as i32;
        let px_h = (logical_h * scale).ceil() as i32;
        self.ensure_buffer(px_w, px_h);

        let dpi = 96.0 * scale;
        if (self.current_dpi - dpi).abs() > 0.01 {
            unsafe { self.rt.SetDpi(dpi, dpi) };
            self.current_dpi = dpi;
        }

        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: px_w,
            bottom: px_h,
        };
        if unsafe { self.rt.BindDC(self.mem_dc, &bind_rect) }.is_err() {
            return;
        }

        let eased = ease_out_cubic(ui.expand_t);
        let pill_h = lerp(PILL_COLLAPSED_H, PILL_EXPANDED_H, eased);
        let pill_rect = DipRect {
            x: PAD_X,
            y: PAD_TOP,
            w: CARD_W,
            h: pill_h,
        };
        ui.pill_rect = pill_rect;

        let full_card_h = ui.card_height(stats.disks.len());
        let card_vis_h = full_card_h * eased;
        let card_y = PAD_TOP + pill_h + PILL_CARD_GAP * eased;
        let card_rect = DipRect {
            x: PAD_X,
            y: card_y,
            w: CARD_W,
            h: card_vis_h,
        };
        ui.card_rect = card_rect;
        ui.card_header_rect = if eased > 0.2 {
            DipRect {
                x: card_rect.x,
                y: card_rect.y,
                w: card_rect.w,
                h: 34.0,
            }
        } else {
            DipRect::default()
        };

        unsafe {
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2::identity());
            self.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            // ---------------------------------------------------------
            // 1. MINI PILL
            // ---------------------------------------------------------
            self.draw_glass_container(pill_rect, 22.0, ui.hover_pill || ui.peeking);

            let top_y = pill_rect.y + 8.0;
            let mut cx = pill_rect.x + 14.0;

            // CPU TEMP
            self.draw_thermometer_icon(cx, top_y + 7.0, rgba(148, 163, 184, 1.0));
            cx += 15.0;
            self.draw_text(
                "CPU TEMP",
                &self.fmt_label_xs,
                DipRect { x: cx, y: top_y, w: 54.0, h: 11.0 },
                rgba(148, 163, 184, 1.0),
            );
            let temp_str = match stats.cpu_temp {
                Some(_) => format!("{:.0}°C", ui.disp_temp),
                None => "--°C".to_string(),
            };
            let temp_col = stats
                .cpu_temp
                .map(|_| temp_color(ui.disp_temp))
                .unwrap_or_else(|| rgba(148, 163, 184, 0.85));
            self.draw_text(
                &temp_str,
                &self.fmt_pill_val,
                DipRect { x: cx, y: top_y + 11.0, w: 54.0, h: 16.0 },
                temp_col,
            );
            cx += 56.0;

            if let Some(div) = self.brush(rgba(255, 255, 255, 0.12)) {
                self.rt.DrawLine(
                    Vector2 { X: cx, Y: top_y + 5.0 },
                    Vector2 { X: cx, Y: top_y + 23.0 },
                    &div,
                    1.0,
                    None,
                );
            }
            cx += 10.0;

            // CPU %
            self.draw_text(
                "CPU",
                &self.fmt_label_xs,
                DipRect { x: cx, y: top_y, w: 38.0, h: 11.0 },
                rgba(148, 163, 184, 1.0),
            );
            self.draw_text(
                &format!("{:.0}%", ui.disp_cpu),
                &self.fmt_pill_val,
                DipRect { x: cx, y: top_y + 11.0, w: 40.0, h: 16.0 },
                rgba(255, 255, 255, 1.0),
            );
            cx += 44.0;

            if let Some(div) = self.brush(rgba(255, 255, 255, 0.12)) {
                self.rt.DrawLine(
                    Vector2 { X: cx, Y: top_y + 5.0 },
                    Vector2 { X: cx, Y: top_y + 23.0 },
                    &div,
                    1.0,
                    None,
                );
            }
            cx += 10.0;

            // RAM %
            self.draw_text(
                "RAM",
                &self.fmt_label_xs,
                DipRect { x: cx, y: top_y, w: 38.0, h: 11.0 },
                rgba(148, 163, 184, 1.0),
            );
            self.draw_text(
                &format!("{:.0}%", ui.disp_ram),
                &self.fmt_pill_val,
                DipRect { x: cx, y: top_y + 11.0, w: 40.0, h: 16.0 },
                rgba(255, 255, 255, 1.0),
            );
            cx += 44.0;

            if let Some(div) = self.brush(rgba(255, 255, 255, 0.12)) {
                self.rt.DrawLine(
                    Vector2 { X: cx, Y: top_y + 5.0 },
                    Vector2 { X: cx, Y: top_y + 23.0 },
                    &div,
                    1.0,
                    None,
                );
            }
            cx += 10.0;

            // NET SPEED
            self.draw_text(
                "NET SPEED",
                &self.fmt_label_xs,
                DipRect { x: cx, y: top_y, w: 72.0, h: 11.0 },
                rgba(148, 163, 184, 1.0),
            );
            self.draw_text(
                &format_speed(stats.net_rx_bps),
                &self.fmt_pill_val,
                DipRect { x: cx, y: top_y + 11.0, w: 74.0, h: 16.0 },
                rgba(255, 255, 255, 1.0),
            );

            // Signal icon + Chevron button
            self.draw_signal_icon(pill_rect.x + pill_rect.w - 56.0, top_y + 6.0, rgba(0, 229, 255, 0.95));

            let btn_cx = pill_rect.x + pill_rect.w - 22.0;
            let btn_cy = top_y + 14.0;
            if let Some(cb) = self.brush(if ui.hover_pill {
                rgba(0, 229, 255, 0.22)
            } else {
                rgba(255, 255, 255, 0.08)
            }) {
                self.rt.FillEllipse(
                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                        point: Vector2 { X: btn_cx, Y: btn_cy },
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    &cb,
                );
            }
            self.draw_chevron(btn_cx, btn_cy, eased * 180.0, rgba(203, 213, 225, 1.0));

            // Collapsed bottom date strip (fades in smoothly when collapsed)
            let date_alpha = (1.0 - eased * 3.0).clamp(0.0, 1.0);
            if date_alpha > 0.02 {
                let sep_y = pill_rect.y + 40.0;
                if let Some(lb) = self.brush(rgba(255, 255, 255, 0.08 * date_alpha)) {
                    self.rt.DrawLine(
                        Vector2 { X: pill_rect.x + 14.0, Y: sep_y },
                        Vector2 { X: pill_rect.x + pill_rect.w - 14.0, Y: sep_y },
                        &lb,
                        1.0,
                        None,
                    );
                }

                let row_y = sep_y + 3.0;
                self.draw_calendar_icon(pill_rect.x + 14.0, row_y + 3.0, rgba(148, 163, 184, date_alpha));
                let solar_str = format!(
                    "{}, {:02}/{:02}/{}",
                    date.solar.weekday_short, date.solar.day, date.solar.month, date.solar.year
                );
                self.draw_text(
                    &solar_str,
                    &self.fmt_pill_date,
                    DipRect {
                        x: pill_rect.x + 31.0,
                        y: row_y,
                        w: 155.0,
                        h: 19.0,
                    },
                    rgba(203, 213, 225, date_alpha),
                );

                let lunar_str = format!(
                    "☾ {:02}/{:02}{} ÂL · {}",
                    date.lunar.day,
                    date.lunar.month,
                    if date.lunar.is_leap { "N" } else { "" },
                    date.lunar.can_chi_year
                );
                self.draw_text(
                    &lunar_str,
                    &self.fmt_pill_date_r,
                    DipRect {
                        x: pill_rect.x + 185.0,
                        y: row_y,
                        w: pill_rect.w - 200.0,
                        h: 19.0,
                    },
                    rgba(0, 229, 255, date_alpha),
                );
            }

            // ---------------------------------------------------------
            // 2. EXPANDED CARD
            // ---------------------------------------------------------
            if card_vis_h > 4.0 {
                self.draw_glass_container(card_rect, 24.0, ui.peeking);

                self.rt.PushAxisAlignedClip(&card_rect.d2d(), Default::default());

                let inner_x = card_rect.x + 14.0;
                let inner_w = card_rect.w - 28.0;
                let mut y = card_rect.y + 14.0;

                // Header row
                if let Some(dot_b) = self.brush(rgba(0, 229, 255, 1.0)) {
                    self.rt.FillEllipse(
                        &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: Vector2 { X: inner_x + 4.5, Y: y + 11.0 },
                            radiusX: 3.5,
                            radiusY: 3.5,
                        },
                        &dot_b,
                    );
                }
                let (header_title, header_col) = if ui.peeking {
                    ("XEM NHANH · ESC", rgba(0, 229, 255, 0.95))
                } else {
                    ("AEROPULSE WIDGET", rgba(148, 163, 184, 1.0))
                };
                self.draw_text(
                    header_title,
                    &self.fmt_label_sm,
                    DipRect {
                        x: inner_x + 14.0,
                        y,
                        w: 160.0,
                        h: 22.0,
                    },
                    header_col,
                );

                let collapse_rect = DipRect {
                    x: inner_x + inner_w - 72.0,
                    y: y + 1.0,
                    w: 72.0,
                    h: 20.0,
                };
                ui.collapse_btn_rect = collapse_rect;
                if let Some(bb) = self.brush(if ui.hover_collapse {
                    rgba(0, 229, 255, 0.22)
                } else {
                    rgba(255, 255, 255, 0.06)
                }) {
                    self.rt.FillRoundedRectangle(&collapse_rect.rr(6.0), &bb);
                }
                self.draw_text(
                    "▲ Thu nhỏ",
                    &self.fmt_btn,
                    collapse_rect,
                    if ui.hover_collapse {
                        rgba(255, 255, 255, 1.0)
                    } else {
                        rgba(148, 163, 184, 1.0)
                    },
                );
                y += 32.0;

                // Section 1: Dual Circular Gauges (CPU USAGE + CPU TEMP)
                let gauge_cy = y + 54.0;
                let left_cx = inner_x + inner_w * 0.25;
                let right_cx = inner_x + inner_w * 0.75;

                let cpu_sub_text = stats.cpu_temp.map(|_| format!("{:.0}°C", ui.disp_temp));
                let cpu_sub = cpu_sub_text.as_deref().map(|s| (s, temp_color(ui.disp_temp)));
                self.draw_arc_gauge(
                    left_cx,
                    gauge_cy,
                    44.0,
                    ui.disp_cpu / 100.0,
                    level_color(ui.disp_cpu),
                    "CPU USAGE",
                    &format!("{:.0}%", ui.disp_cpu),
                    cpu_sub,
                );

                let (temp_frac, temp_main, temp_col, temp_note) = match stats.cpu_temp {
                    Some(_) => (
                        ((ui.disp_temp - 25.0) / 75.0).clamp(0.0, 1.0),
                        format!("{:.0}°C", ui.disp_temp),
                        temp_color(ui.disp_temp),
                        None,
                    ),
                    None => (
                        0.0,
                        "--°C".to_string(),
                        rgba(148, 163, 184, 0.55),
                        Some(("Không có cảm biến", rgba(148, 163, 184, 0.75))),
                    ),
                };
                self.draw_arc_gauge(
                    right_cx,
                    gauge_cy,
                    44.0,
                    temp_frac,
                    temp_col,
                    "CPU TEMP",
                    &temp_main,
                    temp_note,
                );
                y += 124.0;

                // Section 2: RAM USAGE bar
                let ram_box = DipRect {
                    x: inner_x,
                    y,
                    w: inner_w,
                    h: 52.0,
                };
                self.draw_subcard(ram_box, 14.0, rgba(255, 255, 255, 0.08));
                self.draw_chip_icon(ram_box.x + 12.0, ram_box.y + 10.0, rgba(0, 229, 255, 1.0));
                self.draw_text(
                    "RAM USAGE",
                    &self.fmt_label_sm,
                    DipRect {
                        x: ram_box.x + 31.0,
                        y: ram_box.y + 7.0,
                        w: 110.0,
                        h: 18.0,
                    },
                    rgba(226, 232, 240, 1.0),
                );
                let ram_stat_str = format!(
                    "{:.0}% | {} / {} GB",
                    ui.disp_ram,
                    format_gb(stats.ram_used_bytes),
                    format_gb(stats.ram_total_bytes)
                );
                self.draw_text(
                    &ram_stat_str,
                    &self.fmt_mono_r,
                    DipRect {
                        x: ram_box.x + 135.0,
                        y: ram_box.y + 7.0,
                        w: ram_box.w - 147.0,
                        h: 18.0,
                    },
                    rgba(203, 213, 225, 1.0),
                );
                let ram_track = DipRect {
                    x: ram_box.x + 12.0,
                    y: ram_box.y + 32.0,
                    w: ram_box.w - 24.0,
                    h: 9.0,
                };
                if let Some(tb) = self.brush(rgba(15, 23, 42, 0.92)) {
                    self.rt.FillRoundedRectangle(&ram_track.rr(4.5), &tb);
                }
                let ram_fill_w = (ram_track.w * (ui.disp_ram / 100.0).clamp(0.0, 1.0)).max(6.0);
                let ram_fill = DipRect {
                    w: ram_fill_w,
                    ..ram_track
                };
                let ram_c1 = level_color(ui.disp_ram);
                self.fill_linear_h(ram_fill, 4.5, rgba(0, 150, 199, 1.0), ram_c1);
                y += 62.0;

                // Section 3: SSD STORAGE (all fixed drives)
                let visible_disks = stats.disks.len().clamp(1, 4);
                let ssd_h = 28.0 + 21.0 * visible_disks as f32;
                let ssd_box = DipRect {
                    x: inner_x,
                    y,
                    w: inner_w,
                    h: ssd_h,
                };
                self.draw_subcard(ssd_box, 14.0, rgba(255, 255, 255, 0.08));
                self.draw_drive_icon(ssd_box.x + 12.0, ssd_box.y + 8.0, rgba(0, 229, 255, 1.0));
                self.draw_text(
                    "SSD STORAGE",
                    &self.fmt_label_sm,
                    DipRect {
                        x: ssd_box.x + 31.0,
                        y: ssd_box.y + 6.0,
                        w: 120.0,
                        h: 17.0,
                    },
                    rgba(226, 232, 240, 1.0),
                );

                if let Some(first) = stats.disks.first() {
                    let sum_str = format!(
                        "{} / {} GB",
                        format_gb(first.used_bytes),
                        format_gb(first.total_bytes)
                    );
                    self.draw_text(
                        &sum_str,
                        &self.fmt_mono_r,
                        DipRect {
                            x: ssd_box.x + 150.0,
                            y: ssd_box.y + 6.0,
                            w: ssd_box.w - 162.0,
                            h: 17.0,
                        },
                        rgba(203, 213, 225, 1.0),
                    );
                }

                for (idx, disk) in stats.disks.iter().take(4).enumerate() {
                    let ry = ssd_box.y + 27.0 + idx as f32 * 21.0;
                    let pct = ui.disp_disks.get(idx).copied().unwrap_or(disk.usage_percent);

                    self.draw_text(
                        &disk.mount,
                        &self.fmt_mono_l,
                        DipRect {
                            x: ssd_box.x + 12.0,
                            y: ry,
                            w: 24.0,
                            h: 16.0,
                        },
                        rgba(148, 163, 184, 1.0),
                    );

                    let track = DipRect {
                        x: ssd_box.x + 38.0,
                        y: ry + 4.0,
                        w: ssd_box.w - 162.0,
                        h: 8.5,
                    };
                    if let Some(tb) = self.brush(rgba(15, 23, 42, 0.92)) {
                        self.rt.FillRoundedRectangle(&track.rr(4.25), &tb);
                    }
                    let fill_w = (track.w * (pct / 100.0).clamp(0.0, 1.0)).max(6.0);
                    let d_col = level_color(pct);
                    self.fill_linear_h(
                        DipRect { w: fill_w, ..track },
                        4.25,
                        rgba(59, 130, 246, 1.0),
                        d_col,
                    );

                    self.draw_text(
                        &format!("{:.0}%", pct),
                        &self.fmt_mono_r,
                        DipRect {
                            x: ssd_box.x + ssd_box.w - 122.0,
                            y: ry,
                            w: 36.0,
                            h: 16.0,
                        },
                        d_col,
                    );

                    self.draw_text(
                        &format!("{}/{}G", format_gb(disk.used_bytes), format_gb(disk.total_bytes)),
                        &self.fmt_mono_r,
                        DipRect {
                            x: ssd_box.x + ssd_box.w - 84.0,
                            y: ry,
                            w: 72.0,
                            h: 16.0,
                        },
                        rgba(148, 163, 184, 1.0),
                    );
                }
                y += ssd_h + 10.0;

                // Section 4: Network Download / Upload Sparklines
                let net_w = (inner_w - 10.0) * 0.5;
                let down_box = DipRect {
                    x: inner_x,
                    y,
                    w: net_w,
                    h: 68.0,
                };
                let up_box = DipRect {
                    x: inner_x + net_w + 10.0,
                    y,
                    w: net_w,
                    h: 68.0,
                };

                for (box_rect, arrow, label, speed, hist) in [
                    (
                        down_box,
                        "↓",
                        "DOWNLOAD",
                        format_speed(stats.net_rx_bps),
                        &stats.down_history,
                    ),
                    (
                        up_box,
                        "↑",
                        "UPLOAD",
                        format_speed(stats.net_tx_bps),
                        &stats.up_history,
                    ),
                ] {
                    self.draw_subcard(box_rect, 12.0, rgba(255, 255, 255, 0.08));
                    self.draw_text(
                        arrow,
                        &self.fmt_mono_l,
                        DipRect {
                            x: box_rect.x + 9.0,
                            y: box_rect.y + 6.0,
                            w: 14.0,
                            h: 16.0,
                        },
                        rgba(0, 229, 255, 1.0),
                    );
                    self.draw_text(
                        label,
                        &self.fmt_label_sm,
                        DipRect {
                            x: box_rect.x + 21.0,
                            y: box_rect.y + 6.0,
                            w: 70.0,
                            h: 16.0,
                        },
                        rgba(203, 213, 225, 1.0),
                    );
                    self.draw_text(
                        &speed,
                        &self.fmt_mono_r,
                        DipRect {
                            x: box_rect.x + 76.0,
                            y: box_rect.y + 6.0,
                            w: box_rect.w - 86.0,
                            h: 16.0,
                        },
                        rgba(255, 255, 255, 1.0),
                    );

                    self.draw_sparkline(
                        DipRect {
                            x: box_rect.x + 8.0,
                            y: box_rect.y + 26.0,
                            w: box_rect.w - 16.0,
                            h: 36.0,
                        },
                        hist,
                    );
                }
                y += 78.0;

                // Section 5: LỊCH ÂM DƯƠNG
                let cal_box = DipRect {
                    x: inner_x,
                    y,
                    w: inner_w,
                    h: 116.0,
                };
                self.draw_subcard(cal_box, 16.0, rgba(56, 189, 248, 0.24));

                self.draw_calendar_icon(cal_box.x + 12.0, cal_box.y + 9.0, rgba(0, 229, 255, 1.0));
                self.draw_text(
                    "LỊCH ÂM DƯƠNG",
                    &self.fmt_label_sm,
                    DipRect {
                        x: cal_box.x + 30.0,
                        y: cal_box.y + 7.0,
                        w: 140.0,
                        h: 17.0,
                    },
                    rgba(226, 232, 240, 1.0),
                );
                let badge = format!("THG {:02} · {:02}", date.solar.month, date.solar.day);
                self.draw_text(
                    &badge,
                    &self.fmt_mono_r,
                    DipRect {
                        x: cal_box.x + 170.0,
                        y: cal_box.y + 7.0,
                        w: cal_box.w - 182.0,
                        h: 17.0,
                    },
                    rgba(148, 163, 184, 1.0),
                );

                let sep_y = cal_box.y + 29.0;
                if let Some(lb) = self.brush(rgba(255, 255, 255, 0.08)) {
                    self.rt.DrawLine(
                        Vector2 { X: cal_box.x + 12.0, Y: sep_y },
                        Vector2 { X: cal_box.x + cal_box.w - 12.0, Y: sep_y },
                        &lb,
                        1.0,
                        None,
                    );
                    // Vertical split
                    let split_x = cal_box.x + cal_box.w * 0.39;
                    self.rt.DrawLine(
                        Vector2 { X: split_x, Y: sep_y + 8.0 },
                        Vector2 { X: split_x, Y: cal_box.y + cal_box.h - 10.0 },
                        &lb,
                        1.0,
                        None,
                    );
                }

                // Left column: Solar day
                let split_x = cal_box.x + cal_box.w * 0.39;
                let left_w = split_x - cal_box.x;
                self.draw_text(
                    date.solar.weekday_upper,
                    &self.fmt_cal_week,
                    DipRect {
                        x: cal_box.x + 6.0,
                        y: sep_y + 8.0,
                        w: left_w - 12.0,
                        h: 14.0,
                    },
                    rgba(203, 213, 225, 1.0),
                );
                self.draw_text(
                    &format!("{:02}", date.solar.day),
                    &self.fmt_cal_day,
                    DipRect {
                        x: cal_box.x + 6.0,
                        y: sep_y + 23.0,
                        w: left_w - 12.0,
                        h: 38.0,
                    },
                    rgba(255, 255, 255, 1.0),
                );
                let solar_sub = format!(
                    "Dương: {:02} Thg {}, {}",
                    date.solar.day, date.solar.month, date.solar.year
                );
                self.draw_text(
                    &solar_sub,
                    &self.fmt_cal_sub_c,
                    DipRect {
                        x: cal_box.x + 4.0,
                        y: sep_y + 62.0,
                        w: left_w - 8.0,
                        h: 16.0,
                    },
                    rgba(148, 163, 184, 1.0),
                );

                // Right column: Lunar info & Can Chi
                let rx = split_x + 12.0;
                let rw = cal_box.x + cal_box.w - rx - 10.0;

                self.draw_text(
                    &format!("{}  |  Giờ: {}", date.lunar.can_chi_year, date.lunar.can_chi_hour),
                    &self.fmt_cal_sub,
                    DipRect {
                        x: rx,
                        y: sep_y + 8.0,
                        w: rw,
                        h: 15.0,
                    },
                    rgba(148, 163, 184, 1.0),
                );
                self.draw_text(
                    &format!(
                        "THÁNG {:02}{}  |  {:02}",
                        date.lunar.month,
                        if date.lunar.is_leap { "N" } else { "" },
                        date.lunar.day
                    ),
                    &self.fmt_cal_lunar_title,
                    DipRect {
                        x: rx,
                        y: sep_y + 25.0,
                        w: rw,
                        h: 22.0,
                    },
                    rgba(255, 255, 255, 1.0),
                );
                self.draw_text(
                    &format!(
                        "{:02}/{:02}{} ÂL · Tháng {}",
                        date.lunar.day,
                        date.lunar.month,
                        if date.lunar.is_leap { " Nhuận" } else { "" },
                        date.lunar.can_chi_month
                    ),
                    &self.fmt_mono_l,
                    DipRect {
                        x: rx,
                        y: sep_y + 47.0,
                        w: rw,
                        h: 16.0,
                    },
                    rgba(0, 229, 255, 1.0),
                );
                self.draw_text(
                    &format!("Ngày {} · Tiết {}", date.lunar.can_chi_day, date.lunar.tiet_khi),
                    &self.fmt_cal_sub,
                    DipRect {
                        x: rx,
                        y: sep_y + 64.0,
                        w: rw,
                        h: 15.0,
                    },
                    rgba(148, 163, 184, 1.0),
                );

                self.rt.PopAxisAlignedClip();
            }

            let _ = self.rt.EndDraw(None, None);

            // Present per-pixel alpha layered window
            let pt_dst = POINT { x: win_x, y: win_y };
            let size = SIZE {
                cx: px_w,
                cy: px_h,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(self.mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            if !self.dib.is_invalid() {
                SelectObject(self.mem_dc, self.old_bmp);
                let _ = DeleteObject(self.dib.into());
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}
