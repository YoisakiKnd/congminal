//! 工作区帧调度、可见窗格的绘制与脏区提交。
use super::{Damage, Duration, FRAME_INTERVAL, Framebuffer, Instant, SYNC_TIMEOUT, Workspace};
use crate::platform::App;

impl Workspace {
    fn workspace_deadline(&self) -> Option<Instant> {
        if self.search_scanning()
            || self.restoring.is_some()
            || self.history_reclaim_goal != 0
            || crate::resources::current().history_reclaim_pending()
        {
            return Some(Instant::now());
        }
        if !self.enabled {
            return self.driver.deadline().into_iter().chain(self.save_due).min();
        }
        let immediate = self.pending_sweep
            || self.panes.iter().enumerate().any(|(i, p)| {
                if i == self.loaded {
                    self.driver.session.resize_pending()
                        || self.driver.session.output_pending
                        || self.driver.output_copy.is_some()
                        || (p.rect.visible() && self.driver.search.pending())
                } else {
                    let s = p.state.as_ref().unwrap();
                    s.session.resize_pending()
                        || s.session.output_pending
                        || s.output_copy.is_some()
                        || (p.rect.visible() && s.search.pending())
                }
            });
        if immediate {
            return Some(Instant::now());
        }
        self.draw_time()
            .into_iter()
            .chain(self.layout_due)
            .chain(self.save_due)
            .chain(self.driver.font_deadline)
            .chain(self.git.deadline())
            .chain(self.monitor.deadline())
            .chain(self.panes.iter().filter(|p| !p.ended && p.remote.is_none()).filter_map(|p| p.program.deadline()))
            .min()
    }
    pub(super) fn draw_time(&self) -> Option<Instant> {
        if self.driver.occluded {
            return None;
        }
        let paced = self.last_draw + FRAME_INTERVAL;
        if self.chrome_dirty {
            return Some(paced);
        }
        self.panes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.rect.visible())
            .filter_map(|(i, p)| {
                let (dirty, last, sync) = if i == self.loaded {
                    (self.driver.dirty, self.driver.last_draw, self.driver.session.sync_since)
                } else {
                    let s = p.state.as_ref().unwrap();
                    (s.dirty, s.last_draw, s.session.sync_since)
                };
                dirty.then(|| (last + FRAME_INTERVAL).max(sync.map_or(last, |t| t + SYNC_TIMEOUT)).max(paced))
            })
            .min()
    }
    pub(super) fn frame_pending(&self) -> bool {
        if self.driver.occluded {
            return false;
        }
        #[cfg(any(test, feature = "sftp"))]
        if self.sftp_exit_dirty() {
            return true;
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if self.authentication.as_ref().is_some_and(|overlay| overlay.dirty)
            && Instant::now() >= self.last_draw + FRAME_INTERVAL
        {
            return true;
        }
        if !self.enabled {
            return self.driver.needs_redraw();
        }
        self.draw_time().is_some_and(|at| Instant::now() >= at)
    }
    pub(super) fn draw_frame(&mut self) -> Option<(&Framebuffer<'static>, Damage)> {
        #[cfg(any(test, feature = "sftp"))]
        if !self.enabled && self.sftp_exiting() {
            if !self.sftp_exit_dirty() {
                return None;
            }
            self.sftp_exit_paint(true);
            self.last_draw = Instant::now();
            return Some((&self.driver.framebuffer, Damage::new(0, self.driver.framebuffer.height)));
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if !self.enabled && self.authentication.is_some() {
            return self.authentication_draw_single();
        }
        if !self.enabled {
            return self.driver.draw();
        }
        let full = self.full;
        let chrome = self.chrome_dirty;
        let mut regions = Damage::default();
        let mut all = full || chrome;
        let mut top = self.height;
        let mut bottom = 0;
        if full {
            let (width, height) = (self.frame.width, self.frame.height);
            self.frame.fill_rect(0, 0, width, height, self.driver.config.colors.background);
        }
        for index in 0..self.panes.len() {
            let rect = self.panes[index].rect;
            if !rect.visible() {
                continue;
            }
            self.load(index);
            if self.panes[index].generation != self.driver.renderer.generation() {
                self.driver.renderer.invalidate();
                self.driver.dirty = true;
                self.panes[index].generation = self.driver.renderer.generation();
            }
            if full {
                self.driver.renderer.invalidate();
                self.driver.dirty = true;
            }
            let damage = if full || self.driver.needs_redraw() {
                let mut view = self.frame.view(rect.x, rect.y, rect.w, rect.h);
                self.driver.draw_into(&mut view)
            } else {
                None
            };
            if full {
                let height = rect.h.min(self.frame.height.saturating_sub(rect.y));
                regions.add(rect.y, height);
                top = top.min(rect.y.min(self.frame.height));
                bottom = bottom.max((rect.y + height).min(self.frame.height));
            } else if let Some(damage) = damage {
                for band in damage.bands() {
                    let start = band.y.min(rect.h);
                    let end = band.y.saturating_add(band.height).min(rect.h);
                    regions.add(rect.y + start, end.saturating_sub(start));
                }
                top = top.min(rect.y + damage.y.min(rect.h));
                bottom = bottom.max((rect.y + damage.y + damage.height).min(rect.y + rect.h));
            }
        }
        self.restore();
        if !chrome && !full && self.picker.is_none() && !self.tab_popup_open() && bottom > top {
            self.focus_outline();
        }
        if chrome || full || self.tab_popup_open() || self.picker.is_some() {
            self.chrome();
            self.paint_tab_popup();
            self.paint_picker();
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if self.authentication_paint() {
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        if self.transfer_review_paint() {
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        if self.transfer_preparation_paint() {
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        if self.transfer_paths_paint() {
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        #[cfg(any(test, feature = "sftp"))]
        if self.sftp_exit_paint(false) {
            all = true;
            top = 0;
            bottom = self.frame.height;
        }
        self.chrome_dirty = false;
        self.full = false;
        self.last_draw = Instant::now();
        // `then_some` 会先算出实参：bottom < top 时 `bottom - top` 会下溢，所以用惰性版本。
        (bottom > top).then(|| (&self.frame, if all { Damage::new(top, bottom - top) } else { regions }))
    }
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        if self.capture_closing {
            return Some(Instant::now() + Duration::from_millis(50));
        }
        let deadline = self.workspace_deadline();
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let deadline = deadline
            .into_iter()
            .chain(self.authentication.as_ref().and_then(|overlay| {
                if overlay.controller.pending() {
                    Some(Instant::now())
                } else if overlay.dirty && !self.driver.occluded {
                    Some(self.last_draw + FRAME_INTERVAL)
                } else {
                    None
                }
            }))
            .min();
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let deadline = deadline.into_iter().chain(self.sftp_exit_deadline()).chain(self.sftp_ui_deadline()).min();
        deadline
    }
}
