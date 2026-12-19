//! 搜索连接与编辑元数据。认证输入仍由 OpenSSH 与受保护的认证层独立处理。
use super::{
    LeftPage, Workspace,
    picker::{Choice, Target},
    settings::Edit,
};
use crate::config::profiles::{Connection, Profiles};

#[derive(Clone)]
pub(super) enum Operation {
    Manage(Profiles, usize),
    Reconnect(u64),
    Forwards(u64),
}
impl Workspace {
    pub(super) fn connections_menu(&mut self) {
        let mut rows = Vec::new();
        for pane in &self.panes {
            let Some(remote) = &pane.remote else { continue };
            let name = pane.profile.as_ref().map_or("SSH", |(list, i)| list[*i].name.as_str());
            let label = format!("{} · {name}  #{}", remote.phase().label(), pane.id);
            rows.push(Choice::new(label.clone(), Target::Pane(pane.id)));
            if pane.ended {
                rows.push(Choice::new(format!("重连 · {label}"), Target::Connection(Operation::Reconnect(pane.id))))
            }
            if pane.id == self.selected {
                rows.push(Choice::new(format!("管理转发 · {label}"), Target::Connection(Operation::Forwards(pane.id))));
            }
        }
        let profiles = &self.driver.config.connections;
        let mut sorted = profiles.iter().enumerate().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, p)| (&p.group, &p.name));
        for (index, p) in sorted {
            let Connection::Ssh(ssh) = &p.connection else { continue };
            let group = if p.group.is_empty() { "未分组" } else { &p.group };
            rows.push(
                Choice::new(
                    format!("{group} / {} · {} · {} 条转发", p.name, ssh.host, ssh.forwards.len()),
                    Target::Connection(Operation::Manage(profiles.clone(), index)),
                )
                .keywords(&[&p.id]),
            );
        }
        for name in &self.driver.config.ssh.aliases {
            rows.push(Choice::new(format!("OpenSSH · {name}"), Target::Alias(name.clone())))
        }
        if rows.is_empty() {
            return self.notice("未发现 SSH 配置档，可在连接页复制配置示例");
        }
        self.open_picker("SSH · 搜索分组、主机或名称", rows)
    }
    pub(super) fn connection_action(&mut self, op: Operation) {
        match op {
            Operation::Reconnect(id) => {
                if self.index(id).is_some_and(|i| self.panes[i].ended && self.panes[i].remote.is_some())
                    && self.select(id)
                {
                    self.reconnect_remote()
                } else {
                    self.notice("连接状态已变化，请重新选择")
                }
            }
            Operation::Forwards(id) => {
                if id == self.selected && self.open_forwards() {
                    self.left = true;
                    self.left_page = LeftPage::Connections;
                    if let Err(e) = self.relayout() {
                        self.notice(&e)
                    }
                }
            }
            Operation::Manage(profiles, index) => {
                if !profiles.shares(&self.driver.config.connections) {
                    return self.notice("连接配置已变化，请重新选择");
                }
                let p = &profiles[index];
                let Connection::Ssh(ssh) = &p.connection else { return };
                let mut rows = vec![Choice::new(
                    format!("新连接 · {} · {}", p.name, ssh.host),
                    Target::Profile(profiles.clone(), index),
                )];
                if let Ok(doc) = self.config_document() {
                    for (label, key) in [
                        ("名称", "name"),
                        ("分组", "group"),
                        ("主机", "host"),
                        ("用户", "user"),
                        ("端口", "port"),
                        ("跳板", "jump"),
                    ] {
                        rows.push(Choice::new(
                            format!("编辑{label} · {}", p.id),
                            Target::Setting(Edit::Ask(doc.clone(), format!("connections.{}", p.id), key)),
                        ));
                    }
                }
                self.open_picker("配置档 · 编辑只影响后续新连接", rows);
            }
        }
    }
}
