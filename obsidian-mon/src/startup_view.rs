//! Draws the startup apps list and its action bar.

use crate::renderer::{
    draw_text, hit_to_rect, rect_f, rounded_hit, Brushes, HitRect, MonHits, MonRenderer, CARDS_H,
    COL_HEADER_H, FOOTER_H, HEADER_H, ROW_H,
};
use crate::startup::StartupEntry;
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};

pub struct StartupView<'a> {
    /// Already filtered, in display order.
    pub rows: Vec<&'a StartupEntry>,
    pub total: usize,
    pub loaded: bool,
    pub busy: bool,
    pub selected: Option<&'a str>,
    pub message: Option<&'a str>,
}

pub struct ListArea {
    pub width: f32,
    pub height: f32,
    pub scroll: f32,
    pub hovered: Option<usize>,
}

impl MonRenderer {
    pub(crate) unsafe fn draw_startup(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        br: &Brushes,
        view: &StartupView<'_>,
        area: &ListArea,
        hits: &mut MonHits,
    ) {
        let w = area.width;
        let col_y = HEADER_H + CARDS_H;
        let top = col_y + COL_HEADER_H;
        let bottom = area.height - FOOTER_H;
        let (status_l, status_r) = (w - 108.0, w - 18.0);
        let (source_l, source_r) = (status_l - 96.0, status_l - 14.0);
        let name_r = source_l - 10.0;
        let path_l = 44.0 + (name_r - 44.0) * 0.46;

        rt.FillRectangle(&rect_f(0.0, col_y, w, top), &br.header);
        rt.FillRectangle(&rect_f(0.0, col_y, w, col_y + 1.0), &br.divider);
        rt.FillRectangle(&rect_f(0.0, top - 1.0, w, top), &br.divider);
        draw_text(rt, "STARTUP APP", &self.fmt_col_l, rect_f(18.0, col_y, path_l, top), &br.mut_);
        draw_text(rt, "LOCATION", &self.fmt_col_l, rect_f(path_l, col_y, name_r, top), &br.mut_);
        draw_text(rt, "SOURCE", &self.fmt_col_l, rect_f(source_l, col_y, source_r, top), &br.mut_);
        draw_text(rt, "STATUS", &self.fmt_col_r, rect_f(status_l, col_y, status_r, top), &br.mut_);

        rt.PushAxisAlignedClip(&rect_f(0.0, top, w, bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let first = (area.scroll / ROW_H).floor().max(0.0) as usize;
        let count = ((bottom - top) / ROW_H).ceil() as usize + 1;
        for (i, entry) in view.rows.iter().enumerate().skip(first).take(count) {
            let y = top + i as f32 * ROW_H - area.scroll;
            let row = HitRect { x: 8.0, y: y + 1.0, w: w - 16.0, h: ROW_H - 2.0 };
            hits.row_rects.push((i, row));
            let selected = view.selected.is_some_and(|s| s == entry.id());
            if selected {
                rt.FillRoundedRectangle(&rounded_hit(row, 6.0), &br.row_sel);
                let bar = HitRect { x: row.x + 2.0, y: row.y + 6.0, w: 3.0, h: row.h - 12.0 };
                rt.FillRoundedRectangle(&rounded_hit(bar, 1.5), &br.blue);
            } else if area.hovered == Some(i) {
                rt.FillRoundedRectangle(&rounded_hit(row, 6.0), &br.row_hov);
            }

            if let Some(icon) = self.get_or_load_icon(&entry.exe_path) {
                let iy = y + (ROW_H - 18.0) * 0.5;
                rt.DrawBitmap(&icon, Some(&rect_f(18.0, iy, 36.0, iy + 18.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            let title_br = if selected { &br.pri } else if entry.enabled { &br.sec } else { &br.mut_ };
            draw_text(rt, &entry.title, &self.fmt_row_name, rect_f(44.0, y, path_l - 10.0, y + ROW_H), title_br);
            draw_text(rt, &entry.exe_path, &self.fmt_search, rect_f(path_l, y, name_r, y + ROW_H), &br.mut_);
            draw_text(rt, entry.source.label(), &self.fmt_search, rect_f(source_l, y, source_r, y + ROW_H), &br.mut_);

            let pill = HitRect { x: status_l, y: y + 8.0, w: status_r - status_l, h: 22.0 };
            hits.startup_pills.push((i, pill));
            let (fill, text_br) = if entry.enabled { (&br.green_fill, &br.green) } else { (&br.badge, &br.mut_) };
            rt.FillRoundedRectangle(&rounded_hit(pill, 6.0), fill);
            let label = match (entry.locked, entry.enabled) {
                (true, _) => "POLICY",
                (_, true) => "ENABLED",
                _ => "DISABLED",
            };
            draw_text(rt, label, &self.fmt_pill, hit_to_rect(pill), text_br);
        }
        if view.rows.is_empty() {
            let text = if view.loaded { "No matching startup apps" } else { "Loading startup apps..." };
            draw_text(rt, text, &self.fmt_btn, rect_f(0.0, top, w, bottom), &br.mut_);
        }
        self.draw_scrollbar(rt, br, view.rows.len(), area, top, bottom);
        rt.PopAxisAlignedClip();
        self.draw_startup_footer(rt, br, view, area, hits);
    }

    unsafe fn draw_startup_footer(
        &self,
        rt: &ID2D1HwndRenderTarget,
        br: &Brushes,
        view: &StartupView<'_>,
        area: &ListArea,
        hits: &mut MonHits,
    ) {
        let (w, h) = (area.width, area.height);
        let y = h - FOOTER_H;
        rt.FillRectangle(&rect_f(0.0, y, w, h), &br.header);
        rt.FillRectangle(&rect_f(0.0, y, w, y + 1.0), &br.divider);

        let selected = view.rows.iter().find(|e| view.selected.is_some_and(|s| s == e.id()));
        let toggle = HitRect { x: 14.0, y: y + 10.0, w: 98.0, h: 30.0 };
        let folder = HitRect { x: 120.0, y: y + 10.0, w: 122.0, h: 30.0 };
        let taskmgr = HitRect { x: 250.0, y: y + 10.0, w: 86.0, h: 30.0 };
        hits.btn_startup_toggle = toggle;
        hits.btn_open_loc = folder;
        hits.btn_taskmgr = taskmgr;

        let usable = selected.is_some_and(|e| !e.locked) && !view.busy;
        let enabling = selected.is_some_and(|e| !e.enabled);
        let accent = if enabling { &br.green } else { &br.red };
        let soft = if enabling { &br.green_fill } else { &br.red_soft };
        let label = if view.busy { "Working..." } else if enabling { "Enable" } else { "Disable" };
        rt.FillRoundedRectangle(&rounded_hit(toggle, 7.0), if usable { soft } else { &br.surface });
        rt.DrawRoundedRectangle(&rounded_hit(toggle, 7.0), if usable { accent } else { &br.divider }, 1.0, None);
        draw_text(rt, label, &self.fmt_btn, hit_to_rect(toggle), if usable { accent } else { &br.mut_ });

        let folder_br = if selected.is_some() { &br.sec } else { &br.mut_ };
        for (rect, text, text_br) in [(folder, "Open Folder", folder_br), (taskmgr, "Taskmgr", &br.sec)] {
            rt.FillRoundedRectangle(&rounded_hit(rect, 7.0), &br.surface);
            rt.DrawRoundedRectangle(&rounded_hit(rect, 7.0), &br.divider, 1.0, None);
            draw_text(rt, text, &self.fmt_btn, hit_to_rect(rect), text_br);
        }

        let on = view.rows.iter().filter(|e| e.enabled).count();
        let (info, info_br) = match view.message {
            Some(message) => (message.to_string(), &br.yellow),
            None => (format!("{} of {} shown · {} on · Enter toggles", view.rows.len(), view.total, on), &br.mut_),
        };
        draw_text(rt, &info, &self.fmt_footer, rect_f(346.0, y, w - 16.0, h), info_br);
    }
}
