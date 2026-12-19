//! 工作区 UI 独立字号和行距，字体与终端共享字体文件预算。
use super::{Framebuffer, Renderer};
use crate::term::{Flags, char_width};
use crate::ui::{ChromeStyle as Style, chrome_text};

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let component = |shift: u32| (((a >> shift) & 255u32) * (100 - percent) + ((b >> shift) & 255u32) * percent) / 100;
    (component(16) << 16) | (component(8) << 8) | component(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanelColors {
    pub surface: u32,
    pub raised: u32,
    pub text: u32,
    pub muted: u32,
    pub focus: u32,
    pub border: u32,
    pub hover: u32,
    pub pressed: u32,
    pub disabled: u32,
    pub success: u32,
    pub warning: u32,
    pub error: u32,
}

impl Renderer {
    /// 仅打开工作区时加载。终端字号和行高变化不再让按钮、菜单跟着跳动。
    pub(crate) fn prepare_panels(&mut self) {
        if self.panel_fonts.is_some() {
            return;
        }
        self.panel_fonts = Some(Box::new(self.panel_faces.load(self.panel_scale)));
        self.icons.clear();
    }
    pub(crate) fn panel_cell(&self) -> (usize, usize) {
        match &self.panel_fonts {
            Some(fonts) => {
                (fonts.cell_width, fonts.cell_height + (4. * self.panel_scale).round().clamp(2., 32.) as usize)
            }
            None => self.cell_size(),
        }
    }
    pub(crate) fn panel_colors(&self) -> PanelColors {
        let text = self.colors.foreground;
        let surface = mix(self.colors.background, text, 4);
        let tone = |c: u32| {
            let light = |rgb: u32| ((rgb >> 16) & 255) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114;
            if light(c).abs_diff(light(surface)) < 68000 { mix(c, text, 60) } else { c }
        };
        let focus = tone(self.colors.palette[6]);
        PanelColors {
            surface,
            raised: mix(surface, text, 5),
            text,
            muted: mix(surface, text, 72),
            focus,
            border: mix(surface, text, 18),
            hover: mix(surface, focus, 11),
            pressed: mix(surface, focus, 22),
            disabled: mix(surface, text, 38),
            success: tone(self.colors.palette[2]),
            warning: tone(self.colors.palette[3]),
            error: tone(self.colors.palette[1]),
        }
    }

    #[cfg(any(test, feature = "sftp"))]
    pub(crate) fn chrome(&mut self, frame: &mut Framebuffer, bounds: [usize; 4], text: &str, selected: bool) {
        let [x, y, width, height] = bounds;
        frame.fill_rect(
            x,
            y,
            width,
            height,
            if selected { self.colors.selection_background } else { self.colors.background },
        );
        // 放不下时补 `…`：页签标题、侧栏行都是长文本，硬截断会断在半个词上，看起来像画错了。
        let budget = width.saturating_sub(3) / self.fonts.cell_width.max(1);
        let mut col = x + 3;
        for c in chrome_text(text, budget) {
            let c = self.chrome_char(c);
            let cells = char_width(c);
            if col + cells * self.fonts.cell_width > x + width {
                break;
            }
            if cells > 0 {
                self.draw_char(frame, col, y, c, Flags::default(), cells, self.colors.foreground);
                col += cells * self.fonts.cell_width;
            }
        }
    }
    /// 界面图标回退：字体画不出来的图标换成 ASCII，避免侧栏、页签出现缺字方框。
    /// 结果按字缓存（上限 128 条），字体重新加载后清空。
    pub(super) fn chrome_char(&mut self, c: char) -> char {
        if c.is_ascii() {
            return c;
        }
        if let Some(&mapped) = self.icons.get(&c) {
            return mapped;
        }
        let mapped = if self.panel_fonts.as_deref_mut().unwrap_or(&mut self.fonts).has_glyph(c) {
            c
        } else {
            crate::ui::icon_fallback(c).unwrap_or('?')
        };
        if self.icons.len() < 128 {
            self.icons.insert(c, mapped);
        }
        mapped
    }

    /// Fixed-width bucket chart; streams existing history without allocating points or textures.
    pub(crate) fn panel_spark(
        &self,
        frame: &mut Framebuffer,
        bounds: [usize; 4],
        values: impl Iterator<Item = f32>,
        count: usize,
        threshold: u8,
    ) {
        let [x, y, width, height] = bounds;
        let pad = self.panel_cell().0;
        let width = width.saturating_sub(pad * 2);
        let columns = (width / 4).clamp(1, 48).min(count.max(1));
        let gap = (height / 6).max(1);
        let height = height.saturating_sub(gap * 2);
        if width == 0 || height == 0 || count == 0 {
            return;
        }
        frame.fill_rect(x + pad, y + gap + height - 1, width, 1, self.panel_border());
        let mut bucket = 0;
        let mut peak = f32::NAN;
        for (index, value) in values.take(count).enumerate() {
            if value.is_finite() {
                peak = if peak.is_nan() { value } else { peak.max(value) };
            }
            if (index + 1) * columns / count <= bucket && index + 1 != count {
                continue;
            }
            let from = bucket * width / columns;
            let to = (bucket + 1) * width / columns;
            if peak.is_finite() {
                let bar = ((peak.clamp(0.0, 100.0) / 100.0 * height as f32) as usize).max(1);
                frame.fill_rect(
                    x + pad + from,
                    y + gap + height - bar,
                    to.saturating_sub(from + 1).max(1),
                    bar,
                    if threshold > 0 && peak >= f32::from(threshold) {
                        self.panel_colors().warning
                    } else {
                        self.colors.palette[6]
                    },
                );
            }
            peak = f32::NAN;
            bucket += 1;
            if bucket == columns {
                break;
            }
        }
    }

    pub(crate) fn panel_row(&mut self, frame: &mut Framebuffer, bounds: [usize; 4], text: &str, selected: bool) {
        self.panel(frame, bounds, text, Style::Row(selected));
    }
    pub(crate) fn panel_border(&self) -> u32 {
        self.panel_colors().border
    }

    pub(crate) fn panel(&mut self, frame: &mut Framebuffer, bounds: [usize; 4], text: &str, style: Style) {
        let [x, y, width, height] = bounds;
        if width == 0 || height == 0 {
            return;
        }
        let (cw, ch) = self.panel_cell();
        let palette = self.panel_colors();
        let surface = palette.surface;
        let accent = palette.focus;
        let muted = palette.muted;
        let mut foreground = palette.text;
        let mut background = surface;
        let mut centered = false;
        let mut flags = Flags::default();
        let padding = cw.max(4);
        let mut inset = padding;
        match style {
            Style::Muted | Style::Footer => foreground = muted,
            Style::Success => foreground = palette.success,
            Style::Warning => foreground = palette.warning,
            Style::Error => foreground = palette.error,
            Style::TabHover => {
                background = palette.raised;
                centered = true;
                inset = cw / 3;
            }
            Style::Heading => {
                foreground = accent;
                flags = Flags::BOLD;
            }
            Style::Row(true) => background = palette.pressed,
            Style::Tab(selected) => {
                centered = true;
                inset = cw / 3;
                if selected {
                    foreground = accent;
                    background = palette.hover;
                } else {
                    foreground = muted;
                }
            }
            Style::Button { enabled, primary } => {
                centered = true;
                inset = (cw / 3).max(3);
                if !enabled {
                    foreground = palette.disabled;
                } else if primary {
                    background = accent;
                    let luma =
                        ((accent >> 16) & 255u32) * 299 + ((accent >> 8) & 255u32) * 587 + (accent & 255u32) * 114;
                    foreground = if luma >= 115_000 { 0x111827 } else { 0xf8fafc };
                }
            }
            _ => {}
        }
        frame.fill_rect(x, y, width, height, surface);
        match style {
            Style::Button { enabled, .. } => {
                let gap = (ch / 8).max(1);
                let bx = x + gap;
                let by = y + gap;
                let bw = width.saturating_sub(2 * gap);
                let bh = height.saturating_sub(2 * gap);
                frame.fill_rect(bx, by, bw, bh, if enabled { self.panel_border() } else { surface });
                frame.fill_rect(bx + 1, by + 1, bw.saturating_sub(2), bh.saturating_sub(2), background);
            }
            Style::Row(true) => {
                frame.fill_rect(x + 2, y + 1, width.saturating_sub(4), height.saturating_sub(2), background);
                frame.fill_rect(x, y + 2, (cw / 6).max(2), height.saturating_sub(4), accent);
            }
            Style::TabHover => frame.fill_rect(x, y, width, height, background),
            Style::Tab(selected) => {
                frame.fill_rect(x, y, width, height, background);
                let line = (ch / 12).max(1);
                frame.fill_rect(
                    x,
                    y + height.saturating_sub(line),
                    width,
                    line,
                    if selected { accent } else { self.panel_border() },
                );
            }
            _ => {}
        }
        if matches!(style, Style::Surface) {
            return;
        }
        let budget = width.saturating_sub(inset * 2) / cw.max(1);
        let cells = if centered { chrome_text(text, budget).map(char_width).sum::<usize>() } else { 0 };
        let mut tx = if centered { x + width.saturating_sub(cells * cw) / 2 } else { x + inset };
        let glyph_height = self.panel_fonts.as_deref().unwrap_or(&self.fonts).cell_height;
        let ty = y + height.saturating_sub(glyph_height) / 2;
        if height < glyph_height {
            return;
        }
        for c in chrome_text(text, budget) {
            let c = self.chrome_char(c);
            let cells = char_width(c);
            if tx + cells * cw > x + width {
                break;
            }
            if cells > 0 {
                let fonts = self.panel_fonts.as_deref_mut().unwrap_or(&mut self.fonts);
                if let Some(glyph) = fonts.glyph(c, flags.contains(Flags::BOLD), false, false, cells) {
                    super::blend_glyph(
                        frame,
                        tx as i32 + glyph.left,
                        ty as i32 + glyph.top,
                        glyph,
                        foreground,
                        (y, y + height),
                    );
                }
                tx += cells * cw;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    #[ignore = "manual release-mode sidebar paint measurement; no timing threshold"]
    fn warmed_sidebar_paint_cost_and_resource_stability() {
        let mut renderer = Renderer::new(&Config::default(), 1.0);
        let (cw, h) = renderer.cell_size();
        let width = 30 * cw;
        let mut frame = Framebuffer::new(width, 24 * h);
        let paint = |renderer: &mut Renderer, frame: &mut Framebuffer| {
            renderer.panel(frame, [0, 0, width, 24 * h], "", Style::Surface);
            renderer.panel(frame, [0, 0, width, h], "Connections", Style::Tab(true));
            renderer.panel(frame, [0, h, width, h], "Reload", Style::Button { enabled: true, primary: false });
            renderer.panel(frame, [0, 3 * h, width, h], "SSH connections", Style::Heading);
            for row in 5..18 {
                renderer.panel(frame, [0, row * h, width, h], "host = server.example", Style::Muted);
            }
            renderer.panel_spark(frame, [0, 20 * h, width, h], (0..120).map(|n| (n % 100) as f32), 120, 0);
        };
        for _ in 0..10 {
            paint(&mut renderer, &mut frame);
        }
        let pool = crate::resources::current();
        let before = pool.snapshot();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            paint(&mut renderer, &mut frame);
        }
        let elapsed = start.elapsed();
        let after = pool.snapshot();
        assert_eq!(after.used, before.used);
        assert_eq!(after.managed_workers, before.managed_workers);
        assert_eq!(after.latest_tasks, before.latest_tasks);
        eprintln!(
            "sidebar 30x24: 1000 paints {:?}; {:.1} us/paint; managed bytes {} -> {}; workers {} -> {}",
            elapsed,
            elapsed.as_micros() as f64 / 1000.0,
            before.used,
            after.used,
            before.managed_workers,
            after.managed_workers
        );
    }

    #[test]
    fn spark_chart_keeps_unknown_buckets_empty_and_stays_within_its_bounds() {
        let renderer = Renderer::new(&Config::default(), 1.0);
        let mut frame = Framebuffer::new(240, 64);
        frame.pixels.fill(0x123456);
        renderer.panel_spark(&mut frame, [10, 10, 180, 30], [0.0, f32::NAN, 100.0].into_iter(), 3, 0);
        let pad = renderer.cell_size().0;
        let width = 180 - pad * 2;
        let accent = renderer.colors.palette[6];
        for y in 0..frame.height {
            for x in 0..frame.width {
                let pixel = frame.pixels[y * frame.width + x];
                if !(10 + pad..10 + pad + width).contains(&x) || !(10..40).contains(&y) {
                    assert_eq!(pixel, 0x123456, "({x}, {y}) escaped chart bounds");
                }
                if (10 + pad + width / 3..10 + pad + width * 2 / 3).contains(&x) {
                    assert_ne!(pixel, accent, "missing sample must remain a gap");
                }
            }
        }
        assert!(frame.pixels.contains(&accent));
        renderer.panel_spark(&mut frame, [10, 10, 180, 30], [95.0].into_iter(), 1, 90);
        assert!(frame.pixels.contains(&renderer.panel_colors().warning));
        let before = frame.pixels.to_vec();
        renderer.panel_spark(&mut frame, [10, 10, 0, 30], [100.0].into_iter(), 1, 0);
        renderer.panel_spark(&mut frame, [10, 10, 180, 0], [100.0].into_iter(), 1, 0);
        renderer.panel_spark(&mut frame, [10, 10, 180, 30], std::iter::empty(), 0, 0);
        assert_eq!(frame.pixels, before);
    }
}
