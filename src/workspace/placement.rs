//! 计算可见区域，先为所有窗格预留资源，再提交画布及终端尺寸。
use super::{DIVIDER, MAX_GRID_CELLS, MAX_PIXELS, Rect, Workspace, apply_runtime_settings};

impl Workspace {
    pub(super) fn minimum(&self) -> (usize, usize) {
        let (w, h) = self.driver.renderer.pixel_size(8, 3);
        (w as usize, h as usize)
    }
    pub(super) fn center(&self) -> Rect {
        let (_, h) = self.driver.renderer.panel_cell();
        let (left, right) = self.sidebar_widths(self.left, self.right, self.left_width, self.right_width);
        let left = left + usize::from(left > 0) * DIVIDER;
        let right = right + usize::from(right > 0) * DIVIDER;
        Rect { x: left, y: h, w: self.width.saturating_sub(left + right), h: self.height.saturating_sub(2 * h) }
    }
    pub(super) fn relayout(&mut self) -> Result<(), String> {
        if self.width.checked_mul(self.height).is_none_or(|pixels| pixels > MAX_PIXELS)
            || self.width > 16384
            || self.height > 16384
        {
            return Err("工作区画布超过 8M 像素预算，保留现有会话".into());
        }
        self.driver.renderer.prepare_panels();
        let area = self.center();
        let min = self.minimum();
        let mut placed = Vec::new();
        let mut dividers = Vec::new();
        if self.tab_state[self.tab].zoomed {
            placed.push((self.selected, area));
        } else {
            self.tabs[self.tab].layout(area, self.selected, min, &mut Vec::new(), &mut placed, &mut dividers);
        }
        for (_, rect) in &placed {
            let (cols, rows) = self.driver.renderer.grid_size(rect.w, rect.h);
            if cols * rows > MAX_GRID_CELLS {
                return Err("工作区窗格超过 65536 格预算".into());
            }
        }
        // 所有可见窗格先拿到缩放额度，避免后一个拒绝时前一个已经改变文本坐标。
        let mut plans = Vec::new();
        for index in 0..self.panes.len() {
            let Some((_, rect)) = placed.iter().find(|(id, rect)| *id == self.panes[index].id && rect.visible()) else {
                continue;
            };
            let (cols, rows) = self.driver.renderer.grid_size(rect.w, rect.h);
            self.load(index);
            let plan = self.driver.session.prepare_resize(cols, rows).or_else(|_| {
                self.driver.renderer.reclaim_caches();
                self.driver.session.prepare_resize(cols, rows)
            });
            match plan {
                Ok(plan) => plans.push((index, Some(plan))),
                Err(e) => {
                    self.restore();
                    return Err(format!("窗格网格/重排准入失败，保留现有终端：{e}"));
                }
            }
        }
        self.restore();
        if !self.frame.resize(self.width, self.height) {
            self.driver.renderer.reclaim_caches();
            if !self.frame.resize(self.width, self.height) {
                return Err("工作区画布分配失败或超过共享额度".into());
            }
        }
        self.driver.shared_canvas = true;
        self.driver.framebuffer.release();
        self.dividers = dividers;
        let (cell_w, grid_h) = self.driver.renderer.cell_size();
        let cell_h = self.driver.renderer.panel_cell().1;
        self.left_rect =
            if area.x > 0 { Rect { x: 0, y: cell_h, w: area.x - DIVIDER, h: area.h } } else { Rect::default() };
        self.left_edge =
            if area.x > 0 { Rect { x: area.x - DIVIDER, y: cell_h, w: DIVIDER, h: area.h } } else { Rect::default() };
        self.right_rect = if area.x + area.w < self.width {
            Rect { x: area.x + area.w + DIVIDER, y: cell_h, w: self.width - area.x - area.w - DIVIDER, h: area.h }
        } else {
            Rect::default()
        };
        self.right_edge = if self.right_rect.visible() {
            Rect { x: area.x + area.w, y: cell_h, w: DIVIDER, h: area.h }
        } else {
            Rect::default()
        };
        for index in 0..self.panes.len() {
            self.load(index);
            // 字符格子的像素尺寸随字体缩放变化，CSI 14/16 t 的查询按它换算。
            self.driver.session.term.set_cell_pixels(cell_w as u32, grid_h as u32);
            let rect = placed.iter().find(|(id, _)| *id == self.panes[index].id).map(|(_, r)| *r).unwrap_or_default();
            self.panes[index].rect = rect;
            if rect.visible() {
                let plan = plans.iter_mut().find(|(i, _)| *i == index).unwrap().1.take().unwrap();
                if !self.driver.resize_prepared(rect.w as u32, rect.h as u32, plan) {
                    self.restore();
                    return Err("窗格画布分配失败".into());
                }
            } else {
                self.driver.viewport = (0, 0);
            }
            apply_runtime_settings(&self.driver.config, &mut self.driver.session.term);
        }
        self.restore();
        self.chrome_dirty = true;
        self.full = true;
        self.layout_due = None;
        Ok(())
    }
}
