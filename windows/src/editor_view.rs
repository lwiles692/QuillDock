//! Direct2D + DirectWrite custom-drawn editor view with per-logical-line layout caching,
//! Fenwick-tree virtual heights, dual-font Prose/Mono mixing, and multi-cursor/IME rendering.

use std::collections::HashMap;

use quill_core::{FontClass, LineSnapshot, StyleId, ThemePalette, RUN_FLAG_BOLD, RUN_FLAG_ERROR_SQUIGGLE, RUN_FLAG_INLINE_CODE_BG};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_LINE_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_WRAP,
};

use crate::hotkey::to_wide_nul;

pub struct HeightTree {
    tree: Vec<f32>,
    values: Vec<f32>,
    count: usize,
}

impl HeightTree {
    pub fn new(count: usize, default_value: f32) -> Self {
        let count = count.max(1);
        let values = vec![default_value; count];
        let mut tree = vec![0.0f32; count + 1];
        for i in 1..=count {
            tree[i] += default_value;
            let parent = i + (i & (!i + 1));
            if parent <= count {
                tree[parent] += tree[i];
            }
        }
        Self { tree, values, count }
    }

    pub fn total_height(&self) -> f32 {
        self.prefix_sum(self.count)
    }

    pub fn set(&mut self, index: usize, new_value: f32) {
        if index >= self.count {
            return;
        }
        let delta = new_value - self.values[index];
        if delta.abs() < 0.05 {
            return;
        }
        self.values[index] = new_value;
        let mut i = index + 1;
        while i <= self.count {
            self.tree[i] += delta;
            i += i & (!i + 1);
        }
    }

    pub fn prefix_sum(&self, end_exclusive: usize) -> f32 {
        let mut i = end_exclusive.min(self.count);
        let mut sum = 0.0f32;
        while i > 0 {
            sum += self.tree[i];
            i -= i & (!i + 1);
        }
        sum
    }

    pub fn line_at_y(&self, y: f32) -> usize {
        if y <= 0.0 || self.count <= 1 {
            return 0;
        }
        let mut idx = 0usize;
        let mut bit = 1usize;
        while (bit << 1) <= self.count {
            bit <<= 1;
        }
        let mut rem = y;
        while bit > 0 {
            let next = idx + bit;
            if next <= self.count && self.tree[next] <= rem {
                rem -= self.tree[next];
                idx = next;
            }
            bit >>= 1;
        }
        idx.min(self.count - 1)
    }
}

fn color_f(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

pub struct CachedLine {
    pub layout: IDWriteTextLayout,
    pub width: f32,
}

pub struct EditorRenderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: Option<ID2D1HwndRenderTarget>,
    prose_format: Option<IDWriteTextFormat>,
    mono_format: Option<IDWriteTextFormat>,
    heights: HeightTree,
    cache: HashMap<usize, CachedLine>,
    pub scroll_y: f32,
    pub wrap_width: f32,
    pub line_height: f32,
    pub font_size: f32,
    pub dpi: u32,
    pub dark: bool,
    pub caret_visible: bool,
    pub inset_x: f32,
    pub inset_y: f32,
}

impl EditorRenderer {
    pub fn new() -> windows::core::Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut this = Self {
            d2d_factory,
            dwrite_factory,
            render_target: None,
            prose_format: None,
            mono_format: None,
            heights: HeightTree::new(1, 24.0),
            cache: HashMap::new(),
            scroll_y: 0.0,
            wrap_width: 600.0,
            line_height: 24.0,
            font_size: 16.0,
            dpi: 96,
            dark: false,
            caret_visible: true,
            inset_x: 20.0,
            inset_y: 14.0,
        };
        this.rebuild_formats();
        Ok(this)
    }

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn rebuild_formats(&mut self) {
        let s = self.scale();
        let px_prose = self.font_size * s;
        let px_mono = (self.font_size - 1.0).max(10.0) * s;
        self.line_height = (px_prose * 1.42).ceil();
        self.inset_x = 20.0 * s;
        self.inset_y = 14.0 * s;

        let prose_family = to_wide_nul("Segoe UI");
        let mono_family = to_wide_nul("Consolas");
        let locale = to_wide_nul("zh-CN");
        unsafe {
            self.prose_format = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(prose_family.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px_prose,
                    PCWSTR(locale.as_ptr()),
                )
                .ok();
            self.mono_format = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(mono_family.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px_mono,
                    PCWSTR(locale.as_ptr()),
                )
                .ok();
            if let Some(ref f) = self.prose_format {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
            if let Some(ref f) = self.mono_format {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
        }
        self.cache.clear();
    }

    pub fn ensure_target(&mut self, hwnd: HWND, rect: RECT) -> Option<ID2D1HwndRenderTarget> {
        let w = (rect.right - rect.left).max(1) as u32;
        let h = (rect.bottom - rect.top).max(1) as u32;
        self.wrap_width = (w as f32 - self.inset_x * 2.0).max(60.0);

        if let Some(ref rt) = self.render_target {
            let _ = unsafe { rt.Resize(&D2D_SIZE_U { width: w, height: h }) };
            return Some(rt.clone());
        }
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES::default();
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: w, height: h },
            ..Default::default()
        };
        let rt = unsafe {
            self.d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .ok()?
        };
        self.render_target = Some(rt.clone());
        Some(rt)
    }

    pub fn invalidate_lines(&mut self, line_count: usize) {
        self.cache.clear();
        self.heights = HeightTree::new(line_count.max(1), self.line_height);
    }

    pub fn build_line_layout(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        snap: &LineSnapshot,
        palette: &ThemePalette,
    ) -> Option<IDWriteTextLayout> {
        if let Some(cached) = self.cache.get(&snap.line_index) {
            if (cached.width - self.wrap_width).abs() < 0.5 {
                return Some(cached.layout.clone());
            }
        }

        let base_fmt = if snap.is_mono_line {
            self.mono_format.as_ref()?
        } else {
            self.prose_format.as_ref()?
        };
        let utf16: Vec<u16> = snap.text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&utf16, base_fmt, self.wrap_width, 100_000.0)
                .ok()?
        };

        let mono_family = to_wide_nul("Consolas");
        let px_mono = (self.font_size - 1.0).max(10.0) * self.scale();

        for run in &snap.runs {
            if run.len_utf16 == 0 {
                continue;
            }
            let range = DWRITE_TEXT_RANGE {
                startPosition: run.start_utf16,
                length: run.len_utf16,
            };
            unsafe {
                if run.font_class == FontClass::Mono {
                    let _ = layout.SetFontFamilyName(PCWSTR(mono_family.as_ptr()), range);
                    let _ = layout.SetFontSize(px_mono, range);
                } else if run.flags & RUN_FLAG_BOLD != 0 {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range);
                }
                if run.style_id != StyleId::Error {
                    let c = color_f(palette.styles[run.style_id as usize], 1.0);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&c, None) {
                        let _ = layout.SetDrawingEffect(&brush, range);
                    }
                }
            }
        }

        let mut line_metrics = [DWRITE_LINE_METRICS::default(); 64];
        let mut actual_lines: u32 = 1;
        let _ = unsafe { layout.GetLineMetrics(Some(&mut line_metrics), &mut actual_lines) };
        let measured_h = if utf16.is_empty() {
            self.line_height
        } else {
            (actual_lines.max(1) as f32 * self.line_height).max(self.line_height)
        };

        self.heights.set(snap.line_index, measured_h);
        self.cache.insert(
            snap.line_index,
            CachedLine {
                layout: layout.clone(),
                width: self.wrap_width,
            },
        );
        Some(layout)
    }

    pub fn hit_test_line(&self, line_idx: usize, local_x: f32, local_y: f32) -> u32 {
        let Some(cached) = self.cache.get(&line_idx) else {
            return 0;
        };
        let mut is_trailing = windows::Win32::Foundation::BOOL(0);
        let mut is_inside = windows::Win32::Foundation::BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            cached
                .layout
                .HitTestPoint(local_x.max(0.0), local_y.max(0.0), &mut is_trailing, &mut is_inside, &mut metrics)
        }
        .is_ok()
        {
            if is_trailing.as_bool() {
                metrics.textPosition + metrics.length
            } else {
                metrics.textPosition
            }
        } else {
            0
        }
    }

    pub fn caret_pos_in_line(&self, line_idx: usize, utf16_col: u32) -> (f32, f32) {
        let Some(cached) = self.cache.get(&line_idx) else {
            return (0.0, 0.0);
        };
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        let _ = unsafe {
            cached
                .layout
                .HitTestTextPosition(utf16_col, false, &mut x, &mut y, &mut metrics)
        };
        (x, y)
    }

    pub fn paint(
        &mut self,
        hwnd: HWND,
        rect: RECT,
        is_empty: bool,
        line_count: usize,
        focused: bool,
        snapshot_fn: impl Fn(usize) -> LineSnapshot,
    ) {
        let Some(rt) = self.ensure_target(hwnd, rect) else {
            return;
        };
        let palette = ThemePalette::for_mode(self.dark);
        let view_h = (rect.bottom - rect.top).max(1) as f32;
        let max_scroll = (self.heights.total_height() + self.inset_y * 2.0 - view_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color_f(palette.background, 1.0)));

            let Ok(fg_brush): windows::core::Result<ID2D1SolidColorBrush> =
                rt.CreateSolidColorBrush(&color_f(palette.foreground, 1.0), None)
            else {
                let _ = rt.EndDraw(None, None);
                return;
            };
            let accent_brush = rt.CreateSolidColorBrush(&color_f(palette.accent, 1.0), None).ok();
            let sel_brush = rt.CreateSolidColorBrush(&color_f(palette.selection_bg, 0.85), None).ok();
            let match_brush = rt.CreateSolidColorBrush(&color_f(palette.search_match_bg, 0.85), None).ok();
            let active_match_brush = rt.CreateSolidColorBrush(&color_f(palette.search_active_bg, 0.92), None).ok();
            let code_bg_brush = rt.CreateSolidColorBrush(&color_f(palette.inline_code_bg, 1.0), None).ok();
            let err_brush = rt.CreateSolidColorBrush(&color_f(palette.error_underline, 1.0), None).ok();
            let placeholder_brush = rt.CreateSolidColorBrush(&color_f(palette.placeholder, 1.0), None).ok();

            if is_empty {
                if let (Some(fmt), Some(brush)) = (&self.prose_format, &placeholder_brush) {
                    let ph: Vec<u16> = "输入或粘贴文本…".encode_utf16().collect();
                    let box_rect = D2D_RECT_F {
                        left: self.inset_x,
                        top: self.inset_y,
                        right: self.inset_x + self.wrap_width,
                        bottom: self.inset_y + self.line_height,
                    };
                    rt.DrawText(&ph, fmt, &box_rect, brush, Default::default(), Default::default());
                }
                if focused && self.caret_visible {
                    if let Some(ref brush) = accent_brush {
                        let bar = D2D_RECT_F {
                            left: self.inset_x,
                            top: self.inset_y + 2.0,
                            right: self.inset_x + 2.0 * self.scale(),
                            bottom: self.inset_y + self.line_height - 2.0,
                        };
                        rt.FillRectangle(&bar, brush);
                    }
                }
                let _ = rt.EndDraw(None, None);
                return;
            }

            let start_line = self.heights.line_at_y((self.scroll_y - self.inset_y - self.line_height).max(0.0));
            let end_line = self
                .heights
                .line_at_y(self.scroll_y + view_h + self.line_height)
                .min(line_count.saturating_sub(1));

            for line_idx in start_line..=end_line {
                let snap = snapshot_fn(line_idx);
                let Some(layout) = self.build_line_layout(&rt, &snap, &palette) else {
                    continue;
                };
                let top_y = self.inset_y + self.heights.prefix_sum(line_idx) - self.scroll_y;
                let origin = D2D_POINT_2F {
                    x: self.inset_x,
                    y: top_y,
                };

                // Inline code subtle background
                if let Some(ref brush) = code_bg_brush {
                    for run in &snap.runs {
                        if run.flags & RUN_FLAG_INLINE_CODE_BG != 0 {
                            self.fill_range(&rt, &layout, origin, run.start_utf16, run.len_utf16, brush);
                        }
                    }
                }

                // Search matches
                for (mr, is_active) in &snap.search_matches {
                    let b = if *is_active {
                        active_match_brush.as_ref()
                    } else {
                        match_brush.as_ref()
                    };
                    if let Some(brush) = b {
                        self.fill_range(&rt, &layout, origin, mr.start, mr.len, brush);
                    }
                }

                // Selection ranges
                if let Some(ref brush) = sel_brush {
                    for sr in &snap.selections {
                        self.fill_range(&rt, &layout, origin, sr.start, sr.len, brush);
                    }
                }

                // Single-pass ClearType dual-font colored text!
                rt.DrawTextLayout(origin, &layout, &fg_brush, Default::default());

                // Error underlines
                if let Some(ref brush) = err_brush {
                    for run in &snap.runs {
                        if run.flags & RUN_FLAG_ERROR_SQUIGGLE != 0 {
                            let mut metrics = [DWRITE_HIT_TEST_METRICS::default(); 8];
                            let mut actual = 0u32;
                            if layout
                                .HitTestTextRange(run.start_utf16, run.len_utf16, origin.x, origin.y, Some(&mut metrics), &mut actual)
                                .is_ok()
                            {
                                for m in metrics.iter().take(actual as usize) {
                                    let bar = D2D_RECT_F {
                                        left: m.left,
                                        top: m.top + m.height - 2.0,
                                        right: m.left + m.width.max(4.0),
                                        bottom: m.top + m.height,
                                    };
                                    rt.FillRectangle(&bar, brush);
                                }
                            }
                        }
                    }
                }

                // Multi-cursors & mirrored IME composition preview
                for caret in &snap.carets {
                    let mut x = 0.0f32;
                    let mut y = 0.0f32;
                    let mut hm = DWRITE_HIT_TEST_METRICS::default();
                    let _ = layout.HitTestTextPosition(caret.utf16_col, false, &mut x, &mut y, &mut hm);
                    let cx = origin.x + x;
                    let cy = origin.y + y;
                    let mut caret_x = cx;
                    let mut show_caret = true;

                    if let (Some(ref comp), Some(fmt)) = (&caret.composition_text, &self.prose_format) {
                        let cu: Vec<u16> = comp.encode_utf16().collect();
                        if !cu.is_empty() {
                            if let Ok(comp_layout) = self.dwrite_factory.CreateTextLayout(&cu, fmt, 1000.0, self.line_height) {
                                let _ = comp_layout.SetUnderline(
                                    true,
                                    DWRITE_TEXT_RANGE {
                                        startPosition: 0,
                                        length: cu.len() as u32,
                                    },
                                );
                                let sel_start = caret.composition_sel_utf16.start.min(cu.len()) as u32;
                                let sel_end = caret
                                    .composition_sel_utf16
                                    .end
                                    .min(cu.len())
                                    .max(sel_start as usize) as u32;
                                if sel_end > sel_start {
                                    if let Some(ref brush) = sel_brush {
                                        self.fill_range(
                                            &rt,
                                            &comp_layout,
                                            D2D_POINT_2F { x: cx, y: cy },
                                            sel_start,
                                            sel_end - sel_start,
                                            brush,
                                        );
                                    }
                                    show_caret = false;
                                } else {
                                    let mut comp_x = 0.0f32;
                                    let mut comp_y = 0.0f32;
                                    let mut comp_hm = DWRITE_HIT_TEST_METRICS::default();
                                    if comp_layout
                                        .HitTestTextPosition(sel_start, false, &mut comp_x, &mut comp_y, &mut comp_hm)
                                        .is_ok()
                                    {
                                        caret_x = cx + comp_x;
                                    }
                                }
                                rt.DrawTextLayout(
                                    D2D_POINT_2F { x: cx, y: cy },
                                    &comp_layout,
                                    &fg_brush,
                                    Default::default(),
                                );
                            }
                        }
                    }

                    if focused && self.caret_visible && show_caret {
                        if let Some(ref brush) = accent_brush {
                            let bar_w = if caret.is_primary { 2.0 } else { 1.5 } * self.scale();
                            let bar = D2D_RECT_F {
                                left: caret_x,
                                top: cy + 2.0,
                                right: caret_x + bar_w,
                                bottom: cy + self.line_height - 2.0,
                            };
                            rt.FillRectangle(&bar, brush);
                        }
                    }
                }
            }

            if rt.EndDraw(None, None).is_err() {
                // Device lost — drop target AND cached layouts holding stale brushes (B7).
                self.render_target = None;
                self.cache.clear();
            }
        }
    }

    unsafe fn fill_range(
        &self,
        rt: &ID2D1HwndRenderTarget,
        layout: &IDWriteTextLayout,
        origin: D2D_POINT_2F,
        start: u32,
        len: u32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let mut metrics = [DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut actual = 0u32;
        if layout
            .HitTestTextRange(start, len, origin.x, origin.y, Some(&mut metrics), &mut actual)
            .is_ok()
        {
            for m in metrics.iter().take(actual as usize) {
                let r = D2D_RECT_F {
                    left: m.left,
                    top: m.top,
                    right: m.left + m.width.max(2.0),
                    bottom: m.top + m.height.max(self.line_height),
                };
                rt.FillRectangle(&r, brush);
            }
        }
    }

    pub fn total_height(&self) -> f32 {
        self.heights.total_height()
    }

    /// Scrolls the viewport minimally so the primary caret stays visible (A1, R3).
    pub fn ensure_caret_visible(&mut self, line_idx: usize, col_u16: u32, view_h: f32) {
        let (_, cy) = self.caret_pos_in_line(line_idx, col_u16);
        let top = self.inset_y + self.heights.prefix_sum(line_idx) + cy;
        let bottom = top + self.line_height;
        let max_scroll = (self.heights.total_height() + self.inset_y * 2.0 - view_h).max(0.0);
        if top < self.scroll_y + self.inset_y {
            self.scroll_y = (top - self.inset_y).max(0.0);
        } else if bottom > self.scroll_y + view_h - self.inset_y {
            self.scroll_y = (bottom - view_h + self.inset_y).clamp(0.0, max_scroll);
        }
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    pub fn line_at_view_y(&self, view_y: f32) -> usize {
        self.heights.line_at_y((view_y + self.scroll_y - self.inset_y).max(0.0))
    }

    pub fn line_top_y(&self, line_idx: usize) -> f32 {
        self.inset_y + self.heights.prefix_sum(line_idx) - self.scroll_y
    }
}
