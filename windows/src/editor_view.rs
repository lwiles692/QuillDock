//! Direct2D + DirectWrite custom-drawn editor view with content-versioned per-line layout caching,
//! height-preserving Fenwick virtual heights, cached D2D brushes, dual-font Prose/Mono mixing,
//! and zero-allocation overlay rendering.

use std::collections::HashMap;

use quill_core::{
    CaretOverlay, Editor, FontClass, LineSnapshot, StyleId, ThemePalette, Utf16Range,
    RUN_FLAG_BOLD, RUN_FLAG_ERROR_SQUIGGLE, RUN_FLAG_INLINE_CODE_BG,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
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

const MAX_POOL_ENTRIES: usize = 4096;

pub struct HeightTree {
    tree: Vec<f32>,
    values: Vec<f32>,
    count: usize,
}

impl HeightTree {
    pub fn new(count: usize, default_value: f32) -> Self {
        let count = count.max(1);
        let values = vec![default_value; count];
        let mut this = Self {
            tree: vec![0.0f32; count + 1],
            values,
            count,
        };
        this.rebuild_from_values();
        this
    }

    fn rebuild_from_values(&mut self) {
        self.tree.fill(0.0);
        for i in 1..=self.count {
            self.tree[i] += self.values[i - 1];
            let parent = i + (i & (!i + 1));
            if parent <= self.count {
                self.tree[parent] += self.tree[i];
            }
        }
    }

    /// Resizes line count while preserving existing measured heights for `0..min(old, new)`.
    pub fn resize(&mut self, new_count: usize, default_value: f32) {
        let target = new_count.max(1);
        if target == self.count {
            return;
        }
        self.values.resize(target, default_value);
        self.count = target;
        self.tree.resize(target + 1, 0.0);
        self.rebuild_from_values();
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

#[derive(Clone)]
pub struct CachedLine {
    pub version: u64,
    pub is_mono_line: bool,
    pub layout: IDWriteTextLayout,
    pub inline_code_runs: Vec<Utf16Range>,
    pub error_runs: Vec<Utf16Range>,
    pub width: f32,
    pub height: f32,
}

struct CachedBrushes {
    dark: bool,
    fg: ID2D1SolidColorBrush,
    accent: Option<ID2D1SolidColorBrush>,
    sel: Option<ID2D1SolidColorBrush>,
    search_match: Option<ID2D1SolidColorBrush>,
    search_active: Option<ID2D1SolidColorBrush>,
    code_bg: Option<ID2D1SolidColorBrush>,
    err: Option<ID2D1SolidColorBrush>,
    placeholder: Option<ID2D1SolidColorBrush>,
    styles: [Option<ID2D1SolidColorBrush>; StyleId::COUNT],
}

pub struct EditorRenderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: Option<ID2D1HwndRenderTarget>,
    brushes: Option<CachedBrushes>,
    prose_format: Option<IDWriteTextFormat>,
    mono_format: Option<IDWriteTextFormat>,
    mono_family_wide: Vec<u16>,
    heights: HeightTree,
    cache: HashMap<usize, CachedLine>,
    version_pool: HashMap<u64, CachedLine>,
    sel_scratch: Vec<Utf16Range>,
    match_scratch: Vec<(Utf16Range, bool)>,
    caret_scratch: Vec<CaretOverlay>,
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
            brushes: None,
            prose_format: None,
            mono_format: None,
            mono_family_wide: to_wide_nul("Consolas"),
            heights: HeightTree::new(1, 24.0),
            cache: HashMap::new(),
            version_pool: HashMap::new(),
            sel_scratch: Vec::new(),
            match_scratch: Vec::new(),
            caret_scratch: Vec::new(),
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
                    PCWSTR(self.mono_family_wide.as_ptr()),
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
        self.version_pool.clear();
    }

    pub fn invalidate_theme_or_fonts(&mut self, line_count: usize) {
        self.brushes = None;
        self.cache.clear();
        self.version_pool.clear();
        self.heights = HeightTree::new(line_count.max(1), self.line_height);
    }

    /// Incrementally syncs line count after text/style edits WITHOUT wiping valid cached
    /// `IDWriteTextLayout` objects or resetting measured line heights!
    pub fn invalidate_lines(&mut self, line_count: usize) {
        self.heights.resize(line_count.max(1), self.line_height);
    }

    pub fn ensure_target(&mut self, hwnd: HWND, rect: RECT) -> Option<ID2D1HwndRenderTarget> {
        let w = (rect.right - rect.left).max(1) as u32;
        let h = (rect.bottom - rect.top).max(1) as u32;
        let new_wrap = (w as f32 - self.inset_x * 2.0).max(60.0);
        if (new_wrap - self.wrap_width).abs() > 0.5 {
            self.wrap_width = new_wrap;
            self.cache.clear();
            self.version_pool.clear();
        }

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
        self.brushes = None;
        Some(rt)
    }

    fn ensure_brushes(&mut self, rt: &ID2D1HwndRenderTarget, palette: &ThemePalette) -> bool {
        if self.brushes.as_ref().is_some_and(|b| b.dark == self.dark) {
            return true;
        }
        // Theme changed: cached layouts hold `SetDrawingEffect` brushes from old palette.
        self.cache.clear();
        self.version_pool.clear();
        unsafe {
            let Ok(fg) = rt.CreateSolidColorBrush(&color_f(palette.foreground, 1.0), None) else {
                return false;
            };
            let styles = std::array::from_fn(|idx| {
                rt.CreateSolidColorBrush(&color_f(palette.styles[idx], 1.0), None)
                    .ok()
            });
            self.brushes = Some(CachedBrushes {
                dark: self.dark,
                fg,
                accent: rt.CreateSolidColorBrush(&color_f(palette.accent, 1.0), None).ok(),
                sel: rt
                    .CreateSolidColorBrush(&color_f(palette.selection_bg, 0.85), None)
                    .ok(),
                search_match: rt
                    .CreateSolidColorBrush(&color_f(palette.search_match_bg, 0.85), None)
                    .ok(),
                search_active: rt
                    .CreateSolidColorBrush(&color_f(palette.search_active_bg, 0.92), None)
                    .ok(),
                code_bg: rt
                    .CreateSolidColorBrush(&color_f(palette.inline_code_bg, 1.0), None)
                    .ok(),
                err: rt
                    .CreateSolidColorBrush(&color_f(palette.error_underline, 1.0), None)
                    .ok(),
                placeholder: rt
                    .CreateSolidColorBrush(&color_f(palette.placeholder, 1.0), None)
                    .ok(),
                styles,
            });
        }
        true
    }

    fn ensure_line_layout(&mut self, editor: &Editor, line_idx: usize) -> Option<CachedLine> {
        let ver = editor.line_version(line_idx);
        if ver != 0 {
            if let Some(hit) = self.cache.get(&line_idx) {
                if hit.version == ver && (hit.width - self.wrap_width).abs() < 0.5 {
                    return Some(hit.clone());
                }
            }
            if let Some(pooled) = self.version_pool.get(&ver) {
                if (pooled.width - self.wrap_width).abs() < 0.5 {
                    let cloned = pooled.clone();
                    self.heights.set(line_idx, cloned.height);
                    self.cache.insert(line_idx, cloned.clone());
                    return Some(cloned);
                }
            }
        }

        let snap = editor.line_snapshot(line_idx);
        self.build_and_store_line_layout(&snap, ver)
    }

    fn build_and_store_line_layout(
        &mut self,
        snap: &LineSnapshot,
        version: u64,
    ) -> Option<CachedLine> {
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

        let px_mono = (self.font_size - 1.0).max(10.0) * self.scale();
        let mut inline_code_runs = Vec::new();
        let mut error_runs = Vec::new();

        for run in &snap.runs {
            if run.len_utf16 == 0 {
                continue;
            }
            if run.flags & RUN_FLAG_INLINE_CODE_BG != 0 {
                inline_code_runs.push(Utf16Range {
                    start: run.start_utf16,
                    len: run.len_utf16,
                });
            }
            if run.flags & RUN_FLAG_ERROR_SQUIGGLE != 0 {
                error_runs.push(Utf16Range {
                    start: run.start_utf16,
                    len: run.len_utf16,
                });
            }
            let range = DWRITE_TEXT_RANGE {
                startPosition: run.start_utf16,
                length: run.len_utf16,
            };
            unsafe {
                if run.font_class == FontClass::Mono {
                    if !snap.is_mono_line {
                        let _ = layout
                            .SetFontFamilyName(PCWSTR(self.mono_family_wide.as_ptr()), range);
                        let _ = layout.SetFontSize(px_mono, range);
                    }
                } else if run.flags & RUN_FLAG_BOLD != 0 {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range);
                }
                if run.style_id != StyleId::Text && run.style_id != StyleId::Error {
                    if let Some(ref brushes) = self.brushes {
                        if let Some(ref brush) = brushes.styles[run.style_id as usize] {
                            let _ = layout.SetDrawingEffect(brush, range);
                        }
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

        let entry = CachedLine {
            version,
            is_mono_line: snap.is_mono_line,
            layout,
            inline_code_runs,
            error_runs,
            width: self.wrap_width,
            height: measured_h,
        };
        self.heights.set(snap.line_index, measured_h);
        self.cache.insert(snap.line_index, entry.clone());
        if version != 0 {
            if self.version_pool.len() >= MAX_POOL_ENTRIES {
                self.version_pool.clear();
            }
            self.version_pool.insert(version, entry.clone());
        }
        Some(entry)
    }

    pub fn hit_test_line(&self, line_idx: usize, local_x: f32, local_y: f32) -> u32 {
        let Some(cached) = self.cache.get(&line_idx) else {
            return 0;
        };
        let mut is_trailing = windows::Win32::Foundation::BOOL(0);
        let mut is_inside = windows::Win32::Foundation::BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            cached.layout.HitTestPoint(
                local_x.max(0.0),
                local_y.max(0.0),
                &mut is_trailing,
                &mut is_inside,
                &mut metrics,
            )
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

    /// Computes a tight client `RECT` around a single caret so `TIMER_CARET` only invalidates the caret bar.
    pub fn caret_dirty_rect(&self, line_idx: usize, utf16_col: u32) -> RECT {
        let (cx, cy) = self.caret_pos_in_line(line_idx, utf16_col);
        let x = (self.inset_x + cx).floor() as i32;
        let y = (self.line_top_y(line_idx) + cy).floor() as i32;
        let pad = (4.0 * self.scale()).ceil() as i32;
        let h = self.line_height.ceil() as i32 + 4;
        RECT {
            left: (x - pad).max(0),
            top: (y - 2).max(0),
            right: x + pad + 4,
            bottom: y + h,
        }
    }

    pub fn paint(&mut self, hwnd: HWND, rect: RECT, focused: bool, editor: &Editor) {
        let Some(rt) = self.ensure_target(hwnd, rect) else {
            return;
        };
        let palette = ThemePalette::for_mode(self.dark);
        if !self.ensure_brushes(&rt, &palette) {
            return;
        }
        let is_empty = editor.is_empty();
        let line_count = editor.line_count();
        self.heights.resize(line_count.max(1), self.line_height);

        let view_h = (rect.bottom - rect.top).max(1) as f32;
        let max_scroll = (self.heights.total_height() + self.inset_y * 2.0 - view_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color_f(palette.background, 1.0)));

            if is_empty {
                let brushes = self.brushes.as_ref().unwrap();
                if let (Some(fmt), Some(brush)) = (&self.prose_format, &brushes.placeholder) {
                    let ph: Vec<u16> = "输入或粘贴文本…".encode_utf16().collect();
                    let box_rect = D2D_RECT_F {
                        left: self.inset_x,
                        top: self.inset_y,
                        right: self.inset_x + self.wrap_width,
                        bottom: self.inset_y + self.line_height,
                    };
                    rt.DrawText(
                        &ph,
                        fmt,
                        &box_rect,
                        brush,
                        Default::default(),
                        Default::default(),
                    );
                }
                if focused && self.caret_visible {
                    if let Some(ref brush) = brushes.accent {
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

            let start_line = self
                .heights
                .line_at_y((self.scroll_y - self.inset_y - self.line_height).max(0.0));
            let end_line = self
                .heights
                .line_at_y(self.scroll_y + view_h + self.line_height)
                .min(line_count.saturating_sub(1));

            for line_idx in start_line..=end_line {
                let Some(cached) = self.ensure_line_layout(editor, line_idx) else {
                    continue;
                };
                let top_y = self.inset_y + self.heights.prefix_sum(line_idx) - self.scroll_y;
                if top_y > view_h {
                    break;
                }
                if top_y + cached.height < 0.0 {
                    continue;
                }
                let origin = D2D_POINT_2F {
                    x: self.inset_x,
                    y: top_y,
                };

                editor.line_overlays(
                    line_idx,
                    &mut self.sel_scratch,
                    &mut self.match_scratch,
                    &mut self.caret_scratch,
                );

                let brushes = self.brushes.as_ref().unwrap();

                // 1. Inline code subtle background
                if !cached.inline_code_runs.is_empty() {
                    if let Some(ref brush) = brushes.code_bg {
                        for run in &cached.inline_code_runs {
                            Self::fill_range(
                                &rt,
                                &cached.layout,
                                origin,
                                run.start,
                                run.len,
                                self.line_height,
                                brush,
                            );
                        }
                    }
                }

                // 2. Search matches
                for &(mr, is_active) in &self.match_scratch {
                    let b = if is_active {
                        brushes.search_active.as_ref()
                    } else {
                        brushes.search_match.as_ref()
                    };
                    if let Some(brush) = b {
                        Self::fill_range(
                            &rt,
                            &cached.layout,
                            origin,
                            mr.start,
                            mr.len,
                            self.line_height,
                            brush,
                        );
                    }
                }

                // 3. Selection ranges
                if let Some(ref brush) = brushes.sel {
                    for sr in &self.sel_scratch {
                        Self::fill_range(
                            &rt,
                            &cached.layout,
                            origin,
                            sr.start,
                            sr.len,
                            self.line_height,
                            brush,
                        );
                    }
                }

                // 4. Single-pass ClearType dual-font colored text!
                rt.DrawTextLayout(origin, &cached.layout, &brushes.fg, Default::default());

                // 5. Error underlines
                if !cached.error_runs.is_empty() {
                    if let Some(ref brush) = brushes.err {
                        for run in &cached.error_runs {
                            let mut metrics = [DWRITE_HIT_TEST_METRICS::default(); 8];
                            let mut actual = 0u32;
                            if cached
                                .layout
                                .HitTestTextRange(
                                    run.start,
                                    run.len,
                                    origin.x,
                                    origin.y,
                                    Some(&mut metrics),
                                    &mut actual,
                                )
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

                // 6. Multi-cursors & mirrored IME composition preview
                for caret in &self.caret_scratch {
                    let mut x = 0.0f32;
                    let mut y = 0.0f32;
                    let mut hm = DWRITE_HIT_TEST_METRICS::default();
                    let _ = cached.layout.HitTestTextPosition(
                        caret.utf16_col,
                        false,
                        &mut x,
                        &mut y,
                        &mut hm,
                    );
                    let cx = origin.x + x;
                    let cy = origin.y + y;
                    let mut caret_x = cx;
                    let mut show_caret = true;

                    let comp_fmt = if cached.is_mono_line {
                        self.mono_format.as_ref().or(self.prose_format.as_ref())
                    } else {
                        self.prose_format.as_ref()
                    };
                    if let (Some(ref comp), Some(fmt)) = (&caret.composition_text, comp_fmt) {
                        let cu: Vec<u16> = comp.encode_utf16().collect();
                        if !cu.is_empty() {
                            if let Ok(comp_layout) = self.dwrite_factory.CreateTextLayout(
                                &cu,
                                fmt,
                                1000.0,
                                self.line_height,
                            ) {
                                let _ = comp_layout.SetUnderline(
                                    true,
                                    DWRITE_TEXT_RANGE {
                                        startPosition: 0,
                                        length: cu.len() as u32,
                                    },
                                );
                                let sel_start =
                                    caret.composition_sel_utf16.start.min(cu.len()) as u32;
                                let sel_end = caret
                                    .composition_sel_utf16
                                    .end
                                    .min(cu.len())
                                    .max(sel_start as usize)
                                    as u32;
                                if sel_end > sel_start {
                                    if let Some(ref brush) = brushes.sel {
                                        Self::fill_range(
                                            &rt,
                                            &comp_layout,
                                            D2D_POINT_2F { x: cx, y: cy },
                                            sel_start,
                                            sel_end - sel_start,
                                            self.line_height,
                                            brush,
                                        );
                                    }
                                    show_caret = false;
                                } else {
                                    let mut comp_x = 0.0f32;
                                    let mut comp_y = 0.0f32;
                                    let mut comp_hm = DWRITE_HIT_TEST_METRICS::default();
                                    if comp_layout
                                        .HitTestTextPosition(
                                            sel_start,
                                            false,
                                            &mut comp_x,
                                            &mut comp_y,
                                            &mut comp_hm,
                                        )
                                        .is_ok()
                                    {
                                        caret_x = cx + comp_x;
                                    }
                                }
                                rt.DrawTextLayout(
                                    D2D_POINT_2F { x: cx, y: cy },
                                    &comp_layout,
                                    &brushes.fg,
                                    Default::default(),
                                );
                            }
                        }
                    }

                    if focused && self.caret_visible && show_caret {
                        if let Some(ref brush) = brushes.accent {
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
                self.render_target = None;
                self.brushes = None;
                self.cache.clear();
                self.version_pool.clear();
            }
        }
    }

    unsafe fn fill_range(
        rt: &ID2D1HwndRenderTarget,
        layout: &IDWriteTextLayout,
        origin: D2D_POINT_2F,
        start: u32,
        len: u32,
        line_height: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let mut metrics = [DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut actual = 0u32;
        if layout
            .HitTestTextRange(
                start,
                len,
                origin.x,
                origin.y,
                Some(&mut metrics),
                &mut actual,
            )
            .is_ok()
        {
            for m in metrics.iter().take(actual as usize) {
                let r = D2D_RECT_F {
                    left: m.left,
                    top: m.top,
                    right: m.left + m.width.max(2.0),
                    bottom: m.top + m.height.max(line_height),
                };
                rt.FillRectangle(&r, brush);
            }
        }
    }

    pub fn total_height(&self) -> f32 {
        self.heights.total_height()
    }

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
        self.heights
            .line_at_y((view_y + self.scroll_y - self.inset_y).max(0.0))
    }

    pub fn line_top_y(&self, line_idx: usize) -> f32 {
        self.inset_y + self.heights.prefix_sum(line_idx) - self.scroll_y
    }
}
