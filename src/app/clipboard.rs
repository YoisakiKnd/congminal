//! 剪贴板请求、代次校验与粘贴准入。
use super::Congminal;
use crate::{Arc, ClipboardRequest, INPUT_LIMIT, Point, platform, resources, shell};

impl Congminal {
    pub(crate) fn copy(&mut self) {
        if !self.begin_copy() {
            return;
        }
        if self.search.active {
            let text = platform::CopyText::copy(self.search.query(), self.session.term.resource_budget());
            self.queue_copy(text.map(|text| text.with_epoch(self.copy_epoch)).map_err(|error| error.message()));
            return;
        }
        if self.notifications.open {
            return;
        }
        if let Some((start, end)) = self.session.selection.as_ref().and_then(|s| s.range(&self.session.term)) {
            let col = end.col.saturating_add(1).min(self.session.term.row_by_id(end.line).map_or(0, |r| r.cells.len()));
            self.output_copy = Some(
                shell::CopyOutput::new(&self.session.term, (start, Point { col, ..end })).with_epoch(self.copy_epoch),
            );
        }
    }
    pub(crate) fn begin_copy(&mut self) -> bool {
        self.output_copy = None;
        self.clipboard_request = None;
        if self.copy_exhausted {
            self.show_warning_refs(["复制序号已耗尽，请重启窗口"]);
            return false;
        }
        let Some(epoch) = self.copy_epoch.checked_add(1) else {
            self.copy_exhausted = true;
            self.show_warning_refs(["复制序号已耗尽，请重启窗口"]);
            return false;
        };
        self.copy_epoch = epoch;
        true
    }
    pub(crate) fn queue_copy(&mut self, text: Result<platform::CopyText, &'static str>) {
        self.output_copy = None;
        self.clipboard_request = None;
        match text {
            Ok(text) if !self.copy_exhausted && text.epoch() == self.copy_epoch => {
                self.clipboard_request = Some(ClipboardRequest::Copy(text));
            }
            Ok(_) => {}
            Err(message) => self.show_warning_refs([message]),
        }
    }

    /// 粘贴：换行统一成回车；程序开启了 bracketed paste（2004）时用 ESC[200~ … ESC[201~ 包起来，
    /// 并去掉文字里伪造的结束标记，免得粘贴的内容被当成命令执行
    pub(crate) fn paste(&mut self, text: &str) {
        self.paste_in(text, self.session.term.resource_budget().clone());
    }
    pub(super) fn paste_in(&mut self, text: &str, pool: Arc<resources::Budget>) {
        if self.notifications.open {
            return;
        }
        if self.search.active {
            self.search.insert(text, &self.session.term);
            self.dirty = true;
            return;
        }
        // 在换行转换和分配之前检查；加上起止标记后仍能整笔放入输入预算。
        if text.len() > INPUT_LIMIT - 12 {
            self.io_warning("粘贴超过 8 MiB，本次粘贴未发送");
            return;
        }
        self.session.term.scroll_to_bottom();
        let text = match platform::paste_bytes(text, self.session.term.modes().bracketed_paste, &pool) {
            Ok(text) => text,
            Err(message) => {
                self.show_warning_refs([message]);
                return;
            }
        };
        self.write_to_pty(&text);
        self.dirty = true;
    }
}
