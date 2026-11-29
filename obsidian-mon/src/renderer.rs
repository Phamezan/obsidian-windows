use crate::monitor::{destroy_hicon, extract_small_icon, SortCol, SystemSnapshot};
use crate::startup_view::{ListArea, StartupView};
use std::collections::{HashMap, VecDeque};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::HICON;

pub const HEADER_H: f32 = 52.0;
pub const CARDS_H: f32 = 104.0;
pub const COL_HEADER_H: f32 = 34.0;
pub const FOOTER_H: f32 = 50.0;
pub const ROW_H: f32 = 38.0;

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
pub struct MonHits {
    pub header_drag: HitRect,
    pub search_clear: HitRect,
    pub btn_group: HitRect,
    pub btn_flat: HitRect,
    pub btn_pin: HitRect,
    pub btn_close: HitRect,
    pub col_name: HitRect,
    pub col_cpu: HitRect,
    pub col_ram: HitRect,
    pub col_gpu: HitRect,
    pub col_vram: HitRect,
    pub row_rects: Vec<(usize, HitRect)>,
    pub btn_end_task: HitRect,
    pub btn_open_loc: HitRect,
    pub btn_taskmgr: HitRect,
    pub btn_startup: HitRect,
    pub btn_startup_toggle: HitRect,
    pub startup_pills: Vec<(usize, HitRect)>,
}

pub struct ViewState<'a> {
    pub snap: &'a SystemSnapshot,
    pub startup: Option<StartupView<'a>>,
    pub filter: &'a str,
    pub grouped: bool,
    pub pinned: bool,
    pub sort_col: SortCol,
    pub sort_desc: bool,
    pub selected_key: Option<&'a str>,
    pub hovered_row: Option<usize>,
    pub scroll_offset: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct Brushes {
    pub surface: ID2D1SolidColorBrush,
    pub well: ID2D1SolidColorBrush,
    pub header: ID2D1SolidColorBrush,
    pub row_sel: ID2D1SolidColorBrush,
    pub row_hov: ID2D1SolidColorBrush,
    pub badge: ID2D1SolidColorBrush,
    pub divider: ID2D1SolidColorBrush,
    pub blue: ID2D1SolidColorBrush,
    pub blue_soft: ID2D1SolidColorBrush,
    pub blue_fill: ID2D1SolidColorBrush,
    pub green: ID2D1SolidColorBrush,
    pub green_fill: ID2D1SolidColorBrush,
    pub cyan: ID2D1SolidColorBrush,
    pub cyan_fill: ID2D1SolidColorBrush,
    pub yellow: ID2D1SolidColorBrush,
    pub red: ID2D1SolidColorBrush,
    pub red_soft: ID2D1SolidColorBrush,
    pub pri: ID2D1SolidColorBrush,
    pub sec: ID2D1SolidColorBrush,
    pub mut_: ID2D1SolidColorBrush,
}

impl Brushes {
    fn new(rt: &ID2D1HwndRenderTarget) -> windows::core::Result<Self> {
        let make = |c: D2D1_COLOR_F| unsafe { rt.CreateSolidColorBrush(&c, None) };
        Ok(Self {
            surface: make(rgba(13, 13, 17, 1.0))?,
            well: make(rgba(6, 6, 8, 1.0))?,
            header: make(rgba(9, 9, 12, 1.0))?,
            row_sel: make(rgba(20, 20, 26, 1.0))?,
            row_hov: make(rgba(15, 15, 19, 1.0))?,
            badge: make(rgba(24, 24, 30, 1.0))?,
            divider: make(rgba(28, 28, 34, 1.0))?,
            blue: make(rgba(122, 162, 247, 1.0))?,
            blue_soft: make(rgba(122, 162, 247, 0.16))?,
            blue_fill: make(rgba(122, 162, 247, 0.14))?,
            green: make(rgba(166, 227, 161, 1.0))?,
            green_fill: make(rgba(166, 227, 161, 0.14))?,
            cyan: make(rgba(125, 207, 255, 1.0))?,
            cyan_fill: make(rgba(125, 207, 255, 0.14))?,
            yellow: make(rgba(224, 175, 104, 1.0))?,
            red: make(rgba(247, 118, 142, 1.0))?,
            red_soft: make(rgba(247, 118, 142, 0.16))?,
            pri: make(rgba(244, 244, 246, 1.0))?,
            sec: make(rgba(142, 142, 152, 1.0))?,
            mut_: make(rgba(86, 86, 96, 1.0))?,
        })
    }
}

pub struct MonRenderer {
    d2d: ID2D1Factory,
    _dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    target_args: Option<(HWND, u32, u32, f32)>,
    brushes: Option<Brushes>,
    icon_cache: HashMap<String, Option<ID2D1Bitmap>>,

    fmt_title: IDWriteTextFormat,
    pub(crate) fmt_search: IDWriteTextFormat,
    pub(crate) fmt_pill: IDWriteTextFormat,
    fmt_card_lbl: IDWriteTextFormat,
    fmt_card_val: IDWriteTextFormat,
    fmt_card_sub: IDWriteTextFormat,
    pub(crate) fmt_col_l: IDWriteTextFormat,
    pub(crate) fmt_col_r: IDWriteTextFormat,
    pub(crate) fmt_row_name: IDWriteTextFormat,
    fmt_row_badge: IDWriteTextFormat,
    fmt_row_num: IDWriteTextFormat,
    pub(crate) fmt_btn: IDWriteTextFormat,
    pub(crate) fmt_footer: IDWriteTextFormat,
}

impl MonRenderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            let mono = w!("JetBrainsMono NFP");
            let ui = w!("Segoe UI Variable");

            Ok(Self {
                fmt_title: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 12.5, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                fmt_search: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 12.0, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
                fmt_pill: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 10.5, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                fmt_card_lbl: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 10.5, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                fmt_card_val: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 21.0, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                fmt_card_sub: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 10.5, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
                fmt_col_l: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 10.5, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                fmt_col_r: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_BOLD, 10.5, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
                fmt_row_name: make_fmt(&dwrite, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.0, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
                fmt_row_badge: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 10.5, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                fmt_row_num: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
                fmt_btn: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.5, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                fmt_footer: make_fmt(&dwrite, mono, DWRITE_FONT_WEIGHT_NORMAL, 11.0, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
                d2d,
                _dwrite: dwrite,
                wic,
                rt: None,
                target_args: None,
                brushes: None,
                icon_cache: HashMap::new(),
            })
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, phys_w: u32, phys_h: u32, dpi: f32) -> windows::core::Result<()> {
        self.target_args = Some((hwnd, phys_w, phys_h, dpi));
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
            self.rt = Some(self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props)?);
            Ok(())
        }
    }

    pub(crate) fn get_or_load_icon(&mut self, exe_path: &str) -> Option<ID2D1Bitmap> {
        if exe_path.is_empty() {
            return None;
        }
        if let Some(cached) = self.icon_cache.get(exe_path) {
            return cached.clone();
        }
        let rt = self.rt.clone()?;
        let bmp = extract_small_icon(exe_path).and_then(|hicon| {
            let res = self.hicon_to_bitmap(&rt, hicon);
            destroy_hicon(hicon);
            res
        });
        self.icon_cache.insert(exe_path.to_string(), bmp.clone());
        bmp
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

    pub fn paint(&mut self, view: &ViewState<'_>) -> MonHits {
        let mut hits = MonHits::default();
        let Some((rt, br)) = self.target() else {
            return hits;
        };

        let w = view.width;
        let h = view.height;
        let list_top = HEADER_H + CARDS_H + COL_HEADER_H;
        let list_bottom = h - FOOTER_H;

        // Pre-warm icons for visible rows before BeginDraw
        let first_vis = ((view.scroll_offset / ROW_H).floor().max(0.0) as usize).min(view.snap.rows.len());
        let vis_count = (((list_bottom - list_top) / ROW_H).ceil() as usize) + 2;
        let last_vis = (first_vis + vis_count).min(view.snap.rows.len());
        let mut vis_icons: Vec<Option<ID2D1Bitmap>> = Vec::with_capacity(last_vis.saturating_sub(first_vis));
        let icon_rows = if view.startup.is_some() { &[][..] } else { &view.snap.rows[first_vis..last_vis] };
        for row in icon_rows {
            vis_icons.push(self.get_or_load_icon(&row.exe_path));
        }

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&rgba(7, 7, 9, 1.0)));

            // ==================== 1. HEADER BAR ====================
            rt.FillRectangle(&rect_f(0.0, 0.0, w, HEADER_H), &br.header);
            rt.DrawLine(
                D2D_POINT_2F { x: 0.0, y: HEADER_H - 0.5 },
                D2D_POINT_2F { x: w, y: HEADER_H - 0.5 },
                &br.divider,
                1.0,
                None,
            );
            hits.header_drag = HitRect { x: 0.0, y: 0.0, w: 195.0, h: HEADER_H };

            draw_text(&rt, "OBSIDIAN MONITOR", &self.fmt_title, rect_f(18.0, 0.0, 195.0, HEADER_H), &br.pri);

            // Search box
            let search_x = 198.0;
            let search_w = (w - 512.0).max(60.0);
            let search_r = HitRect { x: search_x, y: 11.0, w: search_w, h: 30.0 };
            let search_rr = rounded_hit(search_r, 7.0);
            rt.FillRoundedRectangle(&search_rr, &br.well);
            rt.DrawRoundedRectangle(
                &search_rr,
                if view.filter.is_empty() { &br.divider } else { &br.blue },
                1.0,
                None,
            );
            let search_txt = if view.filter.is_empty() {
                "Type to filter..."
            } else {
                view.filter
            };
            draw_text(
                &rt,
                search_txt,
                &self.fmt_search,
                rect_f(search_x + 10.0, 11.0, search_x + search_w - 26.0, 41.0),
                if view.filter.is_empty() { &br.mut_ } else { &br.pri },
            );
            if !view.filter.is_empty() {
                let clr = HitRect { x: search_x + search_w - 24.0, y: 14.0, w: 20.0, h: 24.0 };
                hits.search_clear = clr;
                draw_text(&rt, "×", &self.fmt_btn, hit_to_rect(clr), &br.sec);
            }

            // Right header controls: [GROUP | FLAT]  [PIN]  [×]
            let close_r = HitRect { x: w - 42.0, y: 11.0, w: 28.0, h: 30.0 };
            hits.btn_close = close_r;
            rt.FillRoundedRectangle(&rounded_hit(close_r, 7.0), &br.surface);
            draw_text(&rt, "×", &self.fmt_btn, hit_to_rect(close_r), &br.sec);

            let pin_r = HitRect { x: close_r.x - 58.0, y: 11.0, w: 50.0, h: 30.0 };
            hits.btn_pin = pin_r;
            rt.FillRoundedRectangle(
                &rounded_hit(pin_r, 7.0),
                if view.pinned { &br.blue_soft } else { &br.surface },
            );
            rt.DrawRoundedRectangle(
                &rounded_hit(pin_r, 7.0),
                if view.pinned { &br.blue } else { &br.divider },
                1.0,
                None,
            );
            draw_text(
                &rt,
                "PIN",
                &self.fmt_pill,
                hit_to_rect(pin_r),
                if view.pinned { &br.blue } else { &br.mut_ },
            );

            let seg_w = 192.0;
            let seg_x = pin_r.x - seg_w - 10.0;
            let seg_rr = D2D1_ROUNDED_RECT {
                rect: rect_f(seg_x, 11.0, seg_x + seg_w, 41.0),
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&seg_rr, &br.well);
            rt.DrawRoundedRectangle(&seg_rr, &br.divider, 1.0, None);

            let grp_r = HitRect { x: seg_x + 2.0, y: 13.0, w: 58.0, h: 26.0 };
            let flt_r = HitRect { x: seg_x + 60.0, y: 13.0, w: 52.0, h: 26.0 };
            hits.btn_group = grp_r;
            hits.btn_flat = flt_r;

            let sta_r = HitRect { x: seg_x + 112.0, y: 13.0, w: 78.0, h: 26.0 };
            hits.btn_startup = sta_r;
            let startup = view.startup.is_some();
            for (rect, label, active) in [
                (grp_r, "GROUP", !startup && view.grouped),
                (flt_r, "FLAT", !startup && !view.grouped),
                (sta_r, "STARTUP", startup),
            ] {
                if active {
                    rt.FillRoundedRectangle(&rounded_hit(rect, 5.0), &br.blue_soft);
                }
                draw_text(&rt, label, &self.fmt_pill, hit_to_rect(rect), if active { &br.blue } else { &br.mut_ });
            }

            // ==================== 2. TELEMETRY SPARKLINE CARDS ====================
            let pad_x = 14.0;
            let gap = 10.0;
            let card_w = (w - pad_x * 2.0 - gap * 2.0) / 3.0;
            let card_y = HEADER_H + 10.0;
            let card_h = CARDS_H - 18.0;

            let cpu_sub = format!("{} threads", view.snap.cpu_cores);
            let ram_sub = format!("{:.1} / {:.0} GB", view.snap.ram_used_gb, view.snap.ram_total_gb);
            let gpu_sub = format!("{:.1} GB VRAM", view.snap.vram_used_gb);

            self.draw_metric_card(
                &rt,
                HitRect { x: pad_x, y: card_y, w: card_w, h: card_h },
                "CPU",
                &format!("{:.0}%", view.snap.cpu_pct),
                &cpu_sub,
                &view.snap.cpu_history,
                &br.surface,
                &br.divider,
                &br.blue,
                &br.blue_fill,
                &br.pri,
                &br.mut_,
            );
            self.draw_metric_card(
                &rt,
                HitRect { x: pad_x + card_w + gap, y: card_y, w: card_w, h: card_h },
                "MEMORY",
                &format!("{:.0}%", view.snap.ram_pct),
                &ram_sub,
                &view.snap.ram_history,
                &br.surface,
                &br.divider,
                &br.green,
                &br.green_fill,
                &br.pri,
                &br.mut_,
            );
            self.draw_metric_card(
                &rt,
                HitRect { x: pad_x + (card_w + gap) * 2.0, y: card_y, w: card_w, h: card_h },
                "GPU",
                &format!("{:.0}%", view.snap.gpu_pct),
                &gpu_sub,
                &view.snap.gpu_history,
                &br.surface,
                &br.divider,
                &br.cyan,
                &br.cyan_fill,
                &br.pri,
                &br.mut_,
            );

            if let Some(startup) = &view.startup {
                let area = ListArea { width: w, height: h, scroll: view.scroll_offset, hovered: view.hovered_row };
                self.draw_startup(&rt, &br, startup, &area, &mut hits);
                self.finish(&rt);
                return hits;
            }

            // ==================== 3. SORTABLE COLUMN HEADERS ====================
            let col_y = HEADER_H + CARDS_H;
            rt.FillRectangle(&rect_f(0.0, col_y, w, list_top), &br.header);
            rt.DrawLine(D2D_POINT_2F { x: 0.0, y: col_y + 0.5 }, D2D_POINT_2F { x: w, y: col_y + 0.5 }, &br.divider, 1.0, None);
            rt.DrawLine(D2D_POINT_2F { x: 0.0, y: list_top - 0.5 }, D2D_POINT_2F { x: w, y: list_top - 0.5 }, &br.divider, 1.0, None);

            // Column X boundaries (right-aligned numeric columns)
            let x_vram_r = w - 18.0;
            let x_vram_l = x_vram_r - 86.0;
            let x_gpu_r = x_vram_l - 10.0;
            let x_gpu_l = x_gpu_r - 74.0;
            let x_ram_r = x_gpu_l - 10.0;
            let x_ram_l = x_ram_r - 92.0;
            let x_cpu_r = x_ram_l - 10.0;
            let x_cpu_l = x_cpu_r - 74.0;
            let x_name_l = 18.0;
            let x_name_r = x_cpu_l - 10.0;

            hits.col_name = HitRect { x: x_name_l, y: col_y, w: x_name_r - x_name_l, h: COL_HEADER_H };
            hits.col_cpu = HitRect { x: x_cpu_l, y: col_y, w: x_cpu_r - x_cpu_l, h: COL_HEADER_H };
            hits.col_ram = HitRect { x: x_ram_l, y: col_y, w: x_ram_r - x_ram_l, h: COL_HEADER_H };
            hits.col_gpu = HitRect { x: x_gpu_l, y: col_y, w: x_gpu_r - x_gpu_l, h: COL_HEADER_H };
            hits.col_vram = HitRect { x: x_vram_l, y: col_y, w: x_vram_r - x_vram_l, h: COL_HEADER_H };

            let arrow = |c: SortCol| -> &str {
                if view.sort_col == c {
                    if view.sort_desc { " ▼" } else { " ▲" }
                } else {
                    ""
                }
            };

            draw_text(&rt, &format!("PROCESS{}", arrow(SortCol::Name)), &self.fmt_col_l, hit_to_rect(hits.col_name), if view.sort_col == SortCol::Name { &br.blue } else { &br.mut_ });
            draw_text(&rt, &format!("CPU{}", arrow(SortCol::Cpu)), &self.fmt_col_r, hit_to_rect(hits.col_cpu), if view.sort_col == SortCol::Cpu { &br.blue } else { &br.mut_ });
            draw_text(&rt, &format!("RAM{}", arrow(SortCol::Ram)), &self.fmt_col_r, hit_to_rect(hits.col_ram), if view.sort_col == SortCol::Ram { &br.blue } else { &br.mut_ });
            draw_text(&rt, &format!("GPU{}", arrow(SortCol::Gpu)), &self.fmt_col_r, hit_to_rect(hits.col_gpu), if view.sort_col == SortCol::Gpu { &br.blue } else { &br.mut_ });
            draw_text(&rt, &format!("VRAM{}", arrow(SortCol::Vram)), &self.fmt_col_r, hit_to_rect(hits.col_vram), if view.sort_col == SortCol::Vram { &br.blue } else { &br.mut_ });

            // ==================== 4. PROCESS LIST ====================
            rt.PushAxisAlignedClip(&rect_f(0.0, list_top, w, list_bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            for (vis_idx, i) in (first_vis..last_vis).enumerate() {
                let row = &view.snap.rows[i];
                let y = list_top + (i as f32) * ROW_H - view.scroll_offset;
                let row_r = HitRect { x: 8.0, y: y + 1.0, w: w - 16.0, h: ROW_H - 2.0 };
                hits.row_rects.push((i, row_r));

                let key = row_selection_key(row, view.grouped);
                let is_sel = view.selected_key.is_some_and(|sk| sk == key);
                let is_hov = view.hovered_row == Some(i);

                if is_sel {
                    rt.FillRoundedRectangle(&rounded_hit(row_r, 6.0), &br.row_sel);
                    let bar = D2D1_ROUNDED_RECT {
                        rect: rect_f(row_r.x + 2.0, row_r.y + 6.0, row_r.x + 5.0, row_r.y + row_r.h - 6.0),
                        radiusX: 1.5,
                        radiusY: 1.5,
                    };
                    rt.FillRoundedRectangle(&bar, &br.blue);
                } else if is_hov {
                    rt.FillRoundedRectangle(&rounded_hit(row_r, 6.0), &br.row_hov);
                }

                // Icon
                if let Some(Some(bmp)) = vis_icons.get(vis_idx) {
                    let iy = y + (ROW_H - 18.0) * 0.5;
                    rt.DrawBitmap(
                        bmp,
                        Some(&rect_f(18.0, iy, 36.0, iy + 18.0)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }

                // Process Name + count/PID badge
                let badge_txt = if view.grouped && row.pids.len() > 1 {
                    format!("{}", row.pids.len())
                } else if !view.grouped {
                    format!("{}", row.pids.first().copied().unwrap_or(0))
                } else {
                    String::new()
                };

                let badge_space = if badge_txt.is_empty() { 0.0 } else { 54.0 };
                draw_text(
                    &rt,
                    &row.name,
                    &self.fmt_row_name,
                    rect_f(44.0, y, x_name_r - badge_space, y + ROW_H),
                    if is_sel { &br.pri } else { &br.sec },
                );

                if !badge_txt.is_empty() {
                    let br_r = HitRect {
                        x: x_name_r - badge_space + 4.0,
                        y: y + 9.0,
                        w: badge_space - 8.0,
                        h: 20.0,
                    };
                    rt.FillRoundedRectangle(&rounded_hit(br_r, 4.0), &br.badge);
                    draw_text(&rt, &badge_txt, &self.fmt_row_badge, hit_to_rect(br_r), &br.mut_);
                }

                // CPU %
                let cpu_br = if row.cpu_pct >= 50.0 {
                    &br.red
                } else if row.cpu_pct >= 20.0 {
                    &br.yellow
                } else if row.cpu_pct >= 0.5 {
                    &br.pri
                } else {
                    &br.mut_
                };
                draw_text(&rt, &format!("{:.1}%", row.cpu_pct), &self.fmt_row_num, rect_f(x_cpu_l, y, x_cpu_r, y + ROW_H), cpu_br);

                // RAM
                let ram_mb = row.ram_bytes as f64 / (1024.0 * 1024.0);
                let ram_br = if ram_mb >= 2048.0 {
                    &br.red
                } else if ram_mb >= 768.0 {
                    &br.yellow
                } else if ram_mb >= 30.0 {
                    &br.pri
                } else {
                    &br.sec
                };
                draw_text(&rt, &format_bytes_short(row.ram_bytes), &self.fmt_row_num, rect_f(x_ram_l, y, x_ram_r, y + ROW_H), ram_br);

                // GPU %
                let gpu_br = if row.gpu_pct >= 50.0 {
                    &br.red
                } else if row.gpu_pct >= 15.0 {
                    &br.cyan
                } else if row.gpu_pct >= 0.5 {
                    &br.pri
                } else {
                    &br.mut_
                };
                draw_text(&rt, &format!("{:.1}%", row.gpu_pct), &self.fmt_row_num, rect_f(x_gpu_l, y, x_gpu_r, y + ROW_H), gpu_br);

                // VRAM
                let vram_br = if row.vram_bytes >= 1024 * 1024 * 1024 {
                    &br.cyan
                } else if row.vram_bytes > 0 {
                    &br.sec
                } else {
                    &br.mut_
                };
                let vram_str = if row.vram_bytes == 0 {
                    "—".to_string()
                } else {
                    format_bytes_short(row.vram_bytes)
                };
                draw_text(&rt, &vram_str, &self.fmt_row_num, rect_f(x_vram_l, y, x_vram_r, y + ROW_H), vram_br);
            }

            // Subtle scrollbar thumb
            let area = ListArea { width: w, height: h, scroll: view.scroll_offset, hovered: None };
            self.draw_scrollbar(&rt, &br, view.snap.rows.len(), &area, list_top, list_bottom);

            rt.PopAxisAlignedClip();

            // ==================== 5. BOTTOM ACTION BAR ====================
            let fy = list_bottom;
            rt.FillRectangle(&rect_f(0.0, fy, w, h), &br.header);
            rt.DrawLine(D2D_POINT_2F { x: 0.0, y: fy + 0.5 }, D2D_POINT_2F { x: w, y: fy + 0.5 }, &br.divider, 1.0, None);

            let has_sel = view.selected_key.is_some();
            let end_r = HitRect { x: 14.0, y: fy + 10.0, w: 98.0, h: 30.0 };
            let loc_r = HitRect { x: end_r.x + end_r.w + 8.0, y: fy + 10.0, w: 122.0, h: 30.0 };
            let tm_r = HitRect { x: loc_r.x + loc_r.w + 8.0, y: fy + 10.0, w: 86.0, h: 30.0 };
            hits.btn_end_task = end_r;
            hits.btn_open_loc = loc_r;
            hits.btn_taskmgr = tm_r;

            rt.FillRoundedRectangle(&rounded_hit(end_r, 7.0), if has_sel { &br.red_soft } else { &br.surface });
            rt.DrawRoundedRectangle(&rounded_hit(end_r, 7.0), if has_sel { &br.red } else { &br.divider }, 1.0, None);
            draw_text(&rt, "End Task", &self.fmt_btn, hit_to_rect(end_r), if has_sel { &br.red } else { &br.mut_ });

            rt.FillRoundedRectangle(&rounded_hit(loc_r, 7.0), &br.surface);
            rt.DrawRoundedRectangle(&rounded_hit(loc_r, 7.0), &br.divider, 1.0, None);
            draw_text(&rt, "Open Folder", &self.fmt_btn, hit_to_rect(loc_r), if has_sel { &br.sec } else { &br.mut_ });

            rt.FillRoundedRectangle(&rounded_hit(tm_r, 7.0), &br.surface);
            rt.DrawRoundedRectangle(&rounded_hit(tm_r, 7.0), &br.divider, 1.0, None);
            draw_text(&rt, "Taskmgr", &self.fmt_btn, hit_to_rect(tm_r), &br.sec);

            let footer_info = format!(
                "{} shown · {} procs · Del end · Esc close",
                view.snap.rows.len(),
                view.snap.total_processes
            );
            draw_text(&rt, &footer_info, &self.fmt_footer, rect_f(tm_r.x + tm_r.w + 10.0, fy, w - 16.0, h), &br.mut_);

            self.finish(&rt);
        }

        hits
    }

    /// The render target and its brushes, rebuilt after a device loss.
    fn target(&mut self) -> Option<(ID2D1HwndRenderTarget, Brushes)> {
        if self.rt.is_none() {
            let (hwnd, w, h, dpi) = self.target_args?;
            self.ensure_target(hwnd, w, h, dpi).ok()?;
        }
        let rt = self.rt.clone()?;
        if self.brushes.is_none() {
            self.brushes = Brushes::new(&rt).ok();
        }
        Some((rt, self.brushes.clone()?))
    }

    unsafe fn finish(&mut self, rt: &ID2D1HwndRenderTarget) {
        if rt.EndDraw(None, None).is_err() {
            self.rt = None;
            self.brushes = None;
            self.icon_cache.clear();
        }
    }

    pub(crate) unsafe fn draw_scrollbar(&self, rt: &ID2D1HwndRenderTarget, br: &Brushes, rows: usize, area: &ListArea, top: f32, bottom: f32) {
        let total = rows as f32 * ROW_H;
        let view_h = (bottom - top).max(1.0);
        if total <= view_h {
            return;
        }
        let thumb_h = ((view_h / total) * view_h).max(28.0);
        let ratio = area.scroll / (total - view_h).max(1.0);
        let y = top + ratio * (view_h - thumb_h);
        let thumb = HitRect { x: area.width - 5.0, y: y + 2.0, w: 3.0, h: thumb_h - 4.0 };
        rt.FillRoundedRectangle(&rounded_hit(thumb, 1.5), &br.badge);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_metric_card(
        &self,
        rt: &ID2D1HwndRenderTarget,
        card: HitRect,
        label: &str,
        value: &str,
        sub: &str,
        history: &VecDeque<f32>,
        br_bg: &ID2D1SolidColorBrush,
        br_border: &ID2D1SolidColorBrush,
        br_accent: &ID2D1SolidColorBrush,
        br_fill: &ID2D1SolidColorBrush,
        br_pri: &ID2D1SolidColorBrush,
        br_mut: &ID2D1SolidColorBrush,
    ) {
        let rr = rounded_hit(card, 9.0);
        rt.FillRoundedRectangle(&rr, br_bg);
        rt.DrawRoundedRectangle(&rr, br_border, 1.0, None);

        draw_text(rt, label, &self.fmt_card_lbl, rect_f(card.x + 12.0, card.y + 7.0, card.x + 90.0, card.y + 23.0), br_accent);
        draw_text(rt, sub, &self.fmt_card_sub, rect_f(card.x + 80.0, card.y + 7.0, card.x + card.w - 12.0, card.y + 23.0), br_mut);
        draw_text(rt, value, &self.fmt_card_val, rect_f(card.x + 12.0, card.y + 24.0, card.x + 110.0, card.y + 52.0), br_pri);

        // Sparkline area along bottom half of card
        let sx = card.x + 10.0;
        let sw = card.w - 20.0;
        let sy_top = card.y + 52.0;
        let sy_bot = card.y + card.h - 8.0;
        let sh = (sy_bot - sy_top).max(4.0);

        if history.len() >= 2 {
            let n = history.len();
            let step_x = sw / (n - 1) as f32;

            // Filled area geometry
            if let Ok(area_geo) = self.d2d.CreatePathGeometry() {
                if let Ok(sink) = area_geo.Open() {
                    let y0 = sy_bot - (history[0].clamp(0.0, 100.0) / 100.0) * sh;
                    sink.BeginFigure(D2D_POINT_2F { x: sx, y: sy_bot }, D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(D2D_POINT_2F { x: sx, y: y0 });
                    for (i, &v) in history.iter().enumerate().skip(1) {
                        let px = sx + i as f32 * step_x;
                        let py = sy_bot - (v.clamp(0.0, 100.0) / 100.0) * sh;
                        sink.AddLine(D2D_POINT_2F { x: px, y: py });
                    }
                    sink.AddLine(D2D_POINT_2F { x: sx + sw, y: sy_bot });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok() {
                        rt.FillGeometry(&area_geo, br_fill, None);
                    }
                }
            }

            // Crisp top stroke line
            if let Ok(line_geo) = self.d2d.CreatePathGeometry() {
                if let Ok(sink) = line_geo.Open() {
                    let y0 = sy_bot - (history[0].clamp(0.0, 100.0) / 100.0) * sh;
                    sink.BeginFigure(D2D_POINT_2F { x: sx, y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    for (i, &v) in history.iter().enumerate().skip(1) {
                        let px = sx + i as f32 * step_x;
                        let py = sy_bot - (v.clamp(0.0, 100.0) / 100.0) * sh;
                        sink.AddLine(D2D_POINT_2F { x: px, y: py });
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        rt.DrawGeometry(&line_geo, br_accent, 1.6, None);
                    }
                }
            }
        }
    }
}

pub fn row_selection_key(row: &crate::monitor::ProcessRow, grouped: bool) -> String {
    if grouped {
        row.name.to_ascii_lowercase()
    } else {
        format!("pid:{}", row.pids.first().copied().unwrap_or(0))
    }
}

fn format_bytes_short(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else if mb >= 100.0 {
        format!("{:.0} MB", mb)
    } else {
        format!("{:.1} MB", mb)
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

pub(crate) unsafe fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    layout: D2D_RECT_F,
    br: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    rt.DrawText(&wide, fmt, &layout, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub(crate) fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

pub(crate) fn hit_to_rect(r: HitRect) -> D2D_RECT_F {
    rect_f(r.x, r.y, r.x + r.w, r.y + r.h)
}

pub(crate) fn rounded_hit(r: HitRect, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: hit_to_rect(r),
        radiusX: rad,
        radiusY: rad,
    }
}
