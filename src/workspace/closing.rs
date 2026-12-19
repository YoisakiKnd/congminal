//! 关闭请求先判断影响范围。确认以前不改变焦点、不取消传输、不启动退出流程。
use super::{Event, Key, Mods, Workspace};
use crate::{pty::Foreground, shell::Phase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Pane(u64),
    Tab(u64),
    Window,
}

impl Workspace {
    fn affected(&self, target: Target, id: u64) -> bool {
        match target {
            Target::Pane(owner) => owner == id,
            Target::Tab(_) => self.tabs[self.tab].contains(id),
            Target::Window => true,
        }
    }

    fn needs_close_confirmation(&self, target: Target) -> bool {
        let whole_window = self.panes.iter().all(|p| self.affected(target, p.id));
        if whole_window && self.git.write_loading {
            return true;
        }
        #[cfg(any(test, feature = "sftp"))]
        if self.sftp.as_ref().is_some_and(|state| state.transferring(|id| whole_window || self.affected(target, id))) {
            return true;
        }
        self.panes.iter().enumerate().any(|(index, p)| {
            if p.ended || !self.affected(target, p.id) {
                return false;
            }
            let session = if index == self.loaded {
                &self.driver.session
            } else {
                &p.state.as_ref().expect("stored pane").session
            };
            session.term.shell.phase == Phase::Running || matches!(session.foreground(), Some(Foreground::Program(_)))
        })
    }

    pub(super) fn defer_close(&mut self, target: Target) -> bool {
        if !self.needs_close_confirmation(target) {
            return false;
        }
        // 身份验证和路径输入拥有专用键盘通道，不能把它们的回车当作退出确认。
        #[cfg(any(test, feature = "sftp"))]
        if self.authentication.is_some()
            || self.sftp.as_ref().is_some_and(super::remote_files::State::transfer_input_active)
        {
            return true;
        }
        self.pending_close = Some(target);
        self.driver.dirty = true;
        self.chrome_dirty = true;
        if !self.enabled {
            self.driver.close_prompt = self.close_message();
        }
        true
    }

    pub(super) fn close_message(&self) -> Option<&'static str> {
        if self.paste_review.is_some() {
            return Some(super::interaction::PASTE_PROMPT);
        }
        Some(match self.pending_close? {
            Target::Pane(_) => "有任务运行，关闭窗格？ Enter 确认 · Esc 取消",
            Target::Tab(_) => "有任务运行，关闭整个标签？ Enter 确认 · Esc 取消",
            Target::Window => "有任务运行，退出窗口？ Enter 确认 · Esc 取消",
        })
    }

    pub(super) fn finish_close(&mut self, target: Target) {
        match target {
            Target::Pane(id) if id == self.selected => self.close(),
            Target::Tab(id) if id == self.selected => {
                if self.tabs.len() == 1 {
                    self.quit = true;
                    return;
                }
                let mut leaves = Vec::new();
                self.tabs[self.tab].leaves(&mut leaves);
                // 一次性确认以后的关闭不再跨到其他标签。
                while leaves.contains(&self.selected) {
                    let old = self.selected;
                    self.close();
                    if self.selected == old {
                        break;
                    }
                }
            }
            Target::Window => self.quit = true,
            _ => self.notice("会话已切换，取消关闭"),
        }
    }

    /// 确认提示显示时只接受明确的按键，异步输出和窗口重绘仍继续处理。
    pub(super) fn handle_close_prompt(&mut self, event: &Event) -> bool {
        let Some(target) = self.pending_close else { return false };
        let confirm = match event {
            Event::Key { key: Key::Enter, mods } if *mods == Mods::default() && self.window_focus => true,
            Event::Key { key: Key::Escape, .. } => false,
            Event::Focus(false) => false,
            Event::Paste(_) | Event::ManagedPaste(_) | Event::PasteFailed => {
                self.paste_target = None;
                return true;
            }
            Event::Focus(true) | Event::Wake | Event::Redraw | Event::Resize { .. } => return false,
            _ => return true,
        };
        self.cancel_close();
        if confirm {
            self.finish_close(target);
        }
        !matches!(event, Event::Focus(false))
    }
    pub(super) fn cancel_close(&mut self) {
        self.pending_close = None;
        self.driver.close_prompt = None;
        self.driver.dirty = true;
        self.chrome_dirty = true;
    }
}
