use crate::windows_enum::WindowEntry;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::HICON;

pub const LEFT_RAIL_W: f32 = 395.0;
pub const FOOTER_H: f32 = 44.0;
pub const META_BAR_H: f32 = 60.0;
pub const RAIL_HEADER_H: f32 = 46.0;
pub const ROW_H: f32 = 60.0;
pub const ROW_GAP: f32 = 4.0;

#[derive(Clone, Copy, Default)]
pub struct HitRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl HitRect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Default)]
pub struct LayoutHits {
    pub pill_all: HitRect,
    pub pill_monitor: HitRect,
    pub row_rects: Vec<HitRect>,
    pub close_rects: Vec<HitRect>,
    pub preview_phys_rect: RECT,
}

pub struct PaintState<'a> {
    pub entries: &'a [WindowEntry],
    pub selected: usize,
    pub hovered_row: Option<usize>,
    pub hovered_close: Option<usize>,
    pub monitor_only: bool,
    pub scroll_offset: f32,
    pub width_dip: f32,
    pub height_dip: f32,
    pub dpi_scale: f32,
    pub has_live_thumb: bool,
}

pub struct Renderer {
    d2d: ID2D1Factory,
    _dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    rt: Option<ID2D1HwndRenderTarget>,

    // Text formats
    fmt_rail_header: IDWriteTextFormat,
    fmt_pill: IDWriteTextFormat,
    fmt_row_app: IDWriteTextFormat,
    fmt_row_sub: IDWriteTextFormat,
    fmt_row_idx: IDWriteTextFormat,
    fmt_close: IDWriteTextFormat,
    fmt_stage_title: IDWriteTextFormat,
    fmt_stage_proc: IDWriteTextFormat,
    fmt_keycap: IDWriteTextFormat,
    fmt_keylabel: IDWriteTextFormat,
    fmt_counter: IDWriteTextFormat,
    fmt_empty: IDWriteTextFormat,

    // Cached bitmaps per current open overlay session (cleared on hide to keep RAM ultra low)
    icon_bitmaps: Vec<Option<ID2D1Bitmap>>,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            let mono = w!("JetBrainsMono NFP");
            let ui = w!("Segoe UI Variable");

            let fmt_rail_header = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 11.5, DWRITE_TEXT_ALIGNMENT_LEADING, false)?;
            let fmt_pill = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 10.5, DWRITE_TEXT_ALIGNMENT_CENTER, false)?;
            let fmt_row_app = make_fmt(&dwrite, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0, DWRITE_TEXT_ALIGNMENT_LEADING, true)?;
            let fmt_row_sub = make_fmt(&dwrite, ui, DWRITE_FONT_WEIGHT_NORMAL, 12.0, DWRITE_TEXT_ALIGNMENT_LEADING, true)?;
            let fmt_row_idx = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0, DWRITE_TEXT_ALIGNMENT_CENTER, false)?;
            let fmt_close = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 16.0, DWRITE_TEXT_ALIGNMENT_CENTER, false)?;
            let fmt_stage_title = make_fmt(&dwrite, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.5, DWRITE_TEXT_ALIGNMENT_LEADING, true)?;
            let fmt_stage_proc = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 11.5, DWRITE_TEXT_ALIGNMENT_LEADING, true)?;
            let fmt_keycap = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.5, DWRITE_TEXT_ALIGNMENT_CENTER, false)?;
            let fmt_keylabel = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 11.5, DWRITE_TEXT_ALIGNMENT_LEADING, false)?;
            let fmt_counter = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 13.0, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?;
            let fmt_empty = make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 12.0, DWRITE_TEXT_ALIGNMENT_CENTER, false)?;

            Ok(Self {
                d2d,
                _dwrite: dwrite,
                wic,
                rt: None,
                fmt_rail_header,
                fmt_pill,
                fmt_row_app,
                fmt_row_sub,
                fmt_row_idx,
                fmt_close,
                fmt_stage_title,
                fmt_stage_proc,
                fmt_keycap,
                fmt_keylabel,
                fmt_counter,
                fmt_empty,
                icon_bitmaps: Vec::new(),
            })
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, phys_w: u32, phys_h: u32, dpi: f32) -> windows::core::Result<()> {
        unsafe {
            let size = D2D_SIZE_U {
                width: phys_w.max(1),
                height: phys_h.max(1),
            };
            if let Some(rt) = &self.rt {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&size);
                return Ok(());
            }

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: size,
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props)?;
            self.rt = Some(rt);
            Ok(())
        }
    }

    pub fn rebuild_icons(&mut self, entries: &[WindowEntry]) {
        self.icon_bitmaps.clear();
        let Some(rt) = &self.rt else { return };
        for e in entries {
            let bmp = e.icon.and_then(|hicon| self.hicon_to_bitmap(rt, hicon));
            self.icon_bitmaps.push(bmp);
        }
    }

    pub fn clear_session_resources(&mut self) {
        self.icon_bitmaps.clear();
        // Drop render target when hidden so GPU/D2D surface RAM is freed while idle!
        self.rt = None;
    }

    fn hicon_to_bitmap(&self, rt: &ID2D1HwndRenderTarget, hicon: HICON) -> Option<ID2D1Bitmap> {
        unsafe {
            let wic_bmp = self.wic.CreateBitmapFromHICON(hicon).ok()?;
            let conv = self.wic.CreateFormatConverter().ok()?;
            conv.Initialize(
                &wic_bmp,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

            let mut w = 0u32;
            let mut h = 0u32;
            conv.GetSize(&mut w, &mut h).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let stride = w * 4;
            let mut pixels = vec![0u8; (stride * h) as usize];
            conv.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;

            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            rt.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                Some(pixels.as_ptr() as *const _),
                stride,
                &props,
            )
            .ok()
        }
    }

    pub fn compute_preview_phys_rect(&self, width_dip: f32, height_dip: f32, dpi_scale: f32) -> RECT {
        let body_h = (height_dip - FOOTER_H).max(1.0);
        let preview_h = (body_h - META_BAR_H).max(1.0);
        RECT {
            left: (LEFT_RAIL_W * dpi_scale).round() as i32,
            top: 0,
            right: (width_dip * dpi_scale).round() as i32,
            bottom: (preview_h * dpi_scale).round() as i32,
        }
    }

    pub fn paint(&mut self, state: &PaintState<'_>) -> LayoutHits {
        let mut hits = LayoutHits::default();
        hits.preview_phys_rect =
            self.compute_preview_phys_rect(state.width_dip, state.height_dip, state.dpi_scale);

        let Some(rt) = &self.rt else {
            return hits;
        };

        let w = state.width_dip;
        let h = state.height_dip;
        let body_h = (h - FOOTER_H).max(1.0);
        let preview_h = (body_h - META_BAR_H).max(1.0);

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&rgba(7, 7, 9, 1.0)));

            let br_rail = brush(rt, rgba(10, 10, 12, 1.0));
            let br_stage = brush(rt, rgba(11, 11, 14, 1.0));
            let br_preview_well = brush(rt, rgba(6, 6, 8, 1.0));
            let br_row_sel = brush(rt, rgba(20, 20, 25, 1.0));
            let br_row_hov = brush(rt, rgba(16, 16, 20, 1.0));
            let br_footer = brush(rt, rgba(9, 9, 11, 1.0));
            let br_keycap = brush(rt, rgba(22, 22, 27, 1.0));
            let br_divider = brush(rt, rgba(28, 28, 34, 1.0));
            let br_accent = brush(rt, rgba(122, 162, 247, 1.0));
            let br_accent_soft = brush(rt, rgba(122, 162, 247, 0.16));
            let br_text_pri = brush(rt, rgba(244, 244, 246, 1.0));
            let br_text_sec = brush(rt, rgba(142, 142, 152, 1.0));
            let br_text_mut = brush(rt, rgba(88, 88, 98, 1.0));
            let br_close_bg = brush(rt, rgba(247, 118, 142, 0.18));
            let br_close_fg = brush(rt, rgba(247, 118, 142, 1.0));

            // 1. Backgrounds: Left rail, Right preview well, Metadata bar, Footer
            rt.FillRectangle(&rect_f(0.0, 0.0, LEFT_RAIL_W, body_h), &br_rail);
            rt.FillRectangle(&rect_f(LEFT_RAIL_W, 0.0, w, preview_h), &br_preview_well);
            rt.FillRectangle(&rect_f(LEFT_RAIL_W, preview_h, w, body_h), &br_stage);
            rt.FillRectangle(&rect_f(0.0, body_h, w, h), &br_footer);

            // Hairline dividers
            rt.DrawLine(
                D2D_POINT_2F { x: LEFT_RAIL_W - 0.5, y: 0.0 },
                D2D_POINT_2F { x: LEFT_RAIL_W - 0.5, y: body_h },
                &br_divider,
                1.0,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: LEFT_RAIL_W, y: preview_h + 0.5 },
                D2D_POINT_2F { x: w, y: preview_h + 0.5 },
                &br_divider,
                1.0,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: 0.0, y: body_h + 0.5 },
                D2D_POINT_2F { x: w, y: body_h + 0.5 },
                &br_divider,
                1.0,
                None,
            );

            // 2. Left Rail Header: "WINDOWS" + [ALL | MONITOR] segmented toggle
            draw_text(
                rt,
                "WINDOWS",
                &self.fmt_rail_header,
                rect_f(22.0, 12.0, 150.0, 38.0),
                &br_text_mut,
            );

            let seg_w = 128.0;
            let seg_h = 26.0;
            let seg_x = LEFT_RAIL_W - 14.0 - seg_w;
            let seg_y = 12.0;
            let seg_rr = D2D1_ROUNDED_RECT {
                rect: rect_f(seg_x, seg_y, seg_x + seg_w, seg_y + seg_h),
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&seg_rr, &br_preview_well);
            rt.DrawRoundedRectangle(&seg_rr, &br_divider, 1.0, None);

            let all_r = HitRect { x: seg_x + 2.0, y: seg_y + 2.0, w: 46.0, h: seg_h - 4.0 };
            let mon_r = HitRect { x: seg_x + 48.0, y: seg_y + 2.0, w: seg_w - 50.0, h: seg_h - 4.0 };
            hits.pill_all = all_r;
            hits.pill_monitor = mon_r;

            if !state.monitor_only {
                rt.FillRoundedRectangle(&rounded_hit(all_r, 5.0), &br_accent_soft);
            } else {
                rt.FillRoundedRectangle(&rounded_hit(mon_r, 5.0), &br_accent_soft);
            }
            draw_text(
                rt,
                "ALL",
                &self.fmt_pill,
                hit_to_rect(all_r),
                if !state.monitor_only { &br_accent } else { &br_text_mut },
            );
            draw_text(
                rt,
                "MONITOR",
                &self.fmt_pill,
                hit_to_rect(mon_r),
                if state.monitor_only { &br_accent } else { &br_text_mut },
            );

            // 3. Left Rail Window List (clipped cleanly inside list area)
            let list_top = RAIL_HEADER_H + 4.0;
            let list_bottom = body_h - 8.0;
            rt.PushAxisAlignedClip(
                &rect_f(0.0, list_top, LEFT_RAIL_W - 1.0, list_bottom),
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );

            if state.entries.is_empty() {
                draw_text(
                    rt,
                    "No windows on this monitor.\nPress Q to show all monitors.",
                    &self.fmt_empty,
                    rect_f(20.0, list_top + 48.0, LEFT_RAIL_W - 20.0, list_top + 120.0),
                    &br_text_mut,
                );
            } else {
                for (i, entry) in state.entries.iter().enumerate() {
                    let y = list_top + (i as f32) * (ROW_H + ROW_GAP) - state.scroll_offset;
                    let row_rect = HitRect {
                        x: 12.0,
                        y,
                        w: LEFT_RAIL_W - 24.0,
                        h: ROW_H,
                    };
                    let close_rect = HitRect {
                        x: row_rect.x + row_rect.w - 34.0,
                        y: y + (ROW_H - 26.0) * 0.5,
                        w: 26.0,
                        h: 26.0,
                    };
                    hits.row_rects.push(row_rect);
                    hits.close_rects.push(close_rect);

                    if y + ROW_H < list_top || y > list_bottom {
                        continue;
                    }

                    let is_sel = i == state.selected;
                    let is_hov = state.hovered_row == Some(i);
                    let is_close_hov = state.hovered_close == Some(i);

                    if is_sel {
                        rt.FillRoundedRectangle(&rounded_hit(row_rect, 9.0), &br_row_sel);
                        // Crisp 3px vertical #7AA2F7 left accent bar
                        let bar = D2D1_ROUNDED_RECT {
                            rect: rect_f(row_rect.x + 5.0, y + 10.0, row_rect.x + 8.0, y + ROW_H - 10.0),
                            radiusX: 1.5,
                            radiusY: 1.5,
                        };
                        rt.FillRoundedRectangle(&bar, &br_accent);
                    } else if is_hov {
                        rt.FillRoundedRectangle(&rounded_hit(row_rect, 9.0), &br_row_hov);
                    }

                    // 24x24 App Icon
                    if let Some(Some(bmp)) = self.icon_bitmaps.get(i) {
                        let ix = row_rect.x + 18.0;
                        let iy = y + (ROW_H - 24.0) * 0.5;
                        rt.DrawBitmap(
                            bmp,
                            Some(&rect_f(ix, iy, ix + 24.0, iy + 24.0)),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }

                    // Two-line text: App Name + Subtitle
                    let tx_l = row_rect.x + 52.0;
                    let tx_r = close_rect.x - 8.0;
                    draw_text(
                        rt,
                        &entry.app_name,
                        &self.fmt_row_app,
                        rect_f(tx_l, y + 10.0, tx_r, y + 31.0),
                        if is_sel { &br_text_pri } else { &br_text_sec },
                    );
                    draw_text(
                        rt,
                        &entry.title,
                        &self.fmt_row_sub,
                        rect_f(tx_l, y + 31.0, tx_r, y + 50.0),
                        if is_sel { &br_text_sec } else { &br_text_mut },
                    );

                    // Right badge: hover '×' close button OR 1-9 quick-jump index
                    if is_hov {
                        if is_close_hov {
                            rt.FillRoundedRectangle(&rounded_hit(close_rect, 6.0), &br_close_bg);
                        }
                        draw_text(
                            rt,
                            "×",
                            &self.fmt_close,
                            hit_to_rect(close_rect),
                            if is_close_hov { &br_close_fg } else { &br_text_sec },
                        );
                    } else if i < 9 {
                        let idx_str = (i + 1).to_string();
                        draw_text(
                            rt,
                            &idx_str,
                            &self.fmt_row_idx,
                            hit_to_rect(close_rect),
                            if is_sel { &br_accent } else { &br_text_mut },
                        );
                    }
                }
            }
            rt.PopAxisAlignedClip();

            // 4. Right Stage: Fallback icon (only if no DWM thumbnail) + Metadata strip
            if let Some(cur) = state.entries.get(state.selected) {
                if !state.has_live_thumb {
                    if let Some(Some(bmp)) = self.icon_bitmaps.get(state.selected) {
                        let cx = LEFT_RAIL_W + (w - LEFT_RAIL_W) * 0.5;
                        let cy = preview_h * 0.5;
                        rt.DrawBitmap(
                            bmp,
                            Some(&rect_f(cx - 36.0, cy - 36.0, cx + 36.0, cy + 36.0)),
                            0.85,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                }

                // Bottom metadata strip
                let my = preview_h;
                if let Some(Some(bmp)) = self.icon_bitmaps.get(state.selected) {
                    let ix = LEFT_RAIL_W + 18.0;
                    let iy = my + (META_BAR_H - 28.0) * 0.5;
                    rt.DrawBitmap(
                        bmp,
                        Some(&rect_f(ix, iy, ix + 28.0, iy + 28.0)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }

                let m_l = LEFT_RAIL_W + 58.0;
                let m_r = w - 18.0;
                draw_text(
                    rt,
                    &cur.title,
                    &self.fmt_stage_title,
                    rect_f(m_l, my + 10.0, m_r, my + 33.0),
                    &br_text_pri,
                );
                let proc_lbl = if cur.process_name.is_empty() {
                    "window".to_string()
                } else {
                    format!("{}.exe", cur.process_name)
                };
                draw_text(
                    rt,
                    &proc_lbl,
                    &self.fmt_stage_proc,
                    rect_f(m_l, my + 33.0, m_r, my + 52.0),
                    &br_text_mut,
                );
            } else {
                let my = preview_h;
                draw_text(
                    rt,
                    "No windows on this monitor",
                    &self.fmt_stage_title,
                    rect_f(LEFT_RAIL_W + 20.0, my + 10.0, w - 18.0, my + 33.0),
                    &br_text_sec,
                );
                draw_text(
                    rt,
                    "Press Q or click ALL to show all monitors",
                    &self.fmt_stage_proc,
                    rect_f(LEFT_RAIL_W + 20.0, my + 33.0, w - 18.0, my + 52.0),
                    &br_text_mut,
                );
            }

            // 5. Bottom TUI Keybind Bar
            let fy = body_h;
            let mut kx = 18.0;
            for (key, lbl, kw, lw) in [
                ("Tab", "cycle", 34.0, 44.0),
                ("Q", "monitor", 24.0, 58.0),
                ("1-9", "jump", 34.0, 40.0),
                ("X", "close", 24.0, 44.0),
                ("Esc", "cancel", 34.0, 52.0),
            ] {
                let cap_r = D2D1_ROUNDED_RECT {
                    rect: rect_f(kx, fy + 11.0, kx + kw, fy + 33.0),
                    radiusX: 5.0,
                    radiusY: 5.0,
                };
                rt.FillRoundedRectangle(&cap_r, &br_keycap);
                rt.DrawRoundedRectangle(&cap_r, &br_divider, 1.0, None);
                draw_text(rt, key, &self.fmt_keycap, cap_r.rect, &br_text_sec);
                draw_text(
                    rt,
                    lbl,
                    &self.fmt_keylabel,
                    rect_f(kx + kw + 6.0, fy + 10.0, kx + kw + 6.0 + lw, fy + 34.0),
                    &br_text_mut,
                );
                kx += kw + lw + 18.0;
            }

            let count_txt = if state.entries.is_empty() {
                "0 / 0".to_string()
            } else {
                format!("{} / {}", state.selected + 1, state.entries.len())
            };
            draw_text(
                rt,
                &count_txt,
                &self.fmt_counter,
                rect_f(w - 110.0, fy + 8.0, w - 18.0, fy + 36.0),
                &br_accent,
            );

            if rt.EndDraw(None, None).is_err() {
                // Device lost -> recreate cleanly next frame
                self.rt = None;
            }
        }

        hits
    }
}

unsafe fn make_fmt(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    size: f32,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    ellipsis: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = dwrite.CreateTextFormat(
        family,
        None,
        weight,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!("en-US"),
    )?;
    fmt.SetTextAlignment(align)?;
    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    if ellipsis {
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let sign = dwrite.CreateEllipsisTrimmingSign(&fmt)?;
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        fmt.SetTrimming(&trim, &sign)?;
    }
    Ok(fmt)
}

unsafe fn brush(rt: &ID2D1HwndRenderTarget, color: D2D1_COLOR_F) -> ID2D1SolidColorBrush {
    rt.CreateSolidColorBrush(&color, None).unwrap()
}

unsafe fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    layout: D2D_RECT_F,
    br: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    rt.DrawText(
        &wide,
        fmt,
        &layout,
        br,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
    );
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn hit_to_rect(r: HitRect) -> D2D_RECT_F {
    rect_f(r.x, r.y, r.x + r.w, r.y + r.h)
}

fn rounded_hit(r: HitRect, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: hit_to_rect(r),
        radiusX: rad,
        radiusY: rad,
    }
}
