use neuzot_shell_common::keyhub::{
    self, Snapshot,
    credentials::{self, Status},
};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Chat(usize),
    Translation(usize),
    Login(usize),
    AddKey(usize),
    ReplaceKey(usize),
    RemoveKey(usize),
    Unlock,
}

impl Action {
    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Refresh => lang.pick("새로고침", "Refresh"),
            Self::Chat(_) => lang.pick("채팅", "Chat"),
            Self::Translation(_) => lang.pick("심층 번역", "Deep translation"),
            Self::Login(_) => lang.pick("로그인", "Log in"),
            Self::AddKey(_) => lang.pick("키 추가", "Add key"),
            Self::ReplaceKey(_) => lang.pick("키 변경", "Edit key"),
            Self::RemoveKey(_) => lang.pick("삭제", "Delete"),
            Self::Unlock => lang.pick("잠금 해제", "Unlock"),
        }
    }

    pub fn index(self) -> Option<usize> {
        match self {
            Self::Refresh | Self::Unlock => None,
            Self::Chat(i)
            | Self::Translation(i)
            | Self::Login(i)
            | Self::AddKey(i)
            | Self::ReplaceKey(i)
            | Self::RemoveKey(i) => Some(i),
        }
    }
}

#[derive(Default)]
pub struct Hub {
    pub snapshot: Snapshot,
    pub keyring: Status,
    pub visible: bool,
    pub pending: Option<Action>,
    pub notice: Option<Result<Action, String>>,
}

pub struct Reply {
    pub snapshot: Snapshot,
    pub keyring: Status,
    pub result: Result<Outcome, String>,
}

#[derive(PartialEq)]
pub enum Outcome {
    Done,
    Cancelled,
}

impl Hub {
    pub fn available(&self, action: Action) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(i) = action.index() else {
            return action == Action::Refresh || self.keyring == Status::Locked;
        };
        let Some(p) = self.snapshot.providers.get(i) else {
            return false;
        };
        match action {
            Action::AddKey(_) => {
                matches!(self.keyring, Status::Ready(_)) && !self.keyring.contains(&p.id)
            }
            Action::ReplaceKey(_) | Action::RemoveKey(_) => self.keyring.contains(&p.id),
            _ => p.installed,
        }
    }

    pub fn start(&mut self, action: Action) -> Option<String> {
        if !self.available(action) {
            return None;
        }
        let id = if let Some(i) = action.index() {
            let p = self.snapshot.providers.get(i)?;
            p.id.clone()
        } else {
            String::new()
        };
        self.notice = None;
        self.pending = Some(action);
        Some(id)
    }

    pub fn finish(&mut self, reply: Reply) -> bool {
        let action = self.pending.take();
        self.snapshot = reply.snapshot;
        self.keyring = reply.keyring;
        let sync_chat =
            matches!(action, Some(Action::Chat(_))) && reply.result == Ok(Outcome::Done);
        self.notice = action.and_then(|a| match reply.result {
            Ok(Outcome::Cancelled) => None,
            other => Some(other.map(|_| a)),
        });
        sync_chat
    }
}

fn manage(op: &str, id: &str) -> Result<Outcome, String> {
    let path = std::env::current_exe()
        .map_err(|_| "키허브를 찾을 수 없습니다")?
        .with_file_name("neuzot-keyhub");
    let mut child = Command::new(path);
    child.args(["api", op]);
    if !id.is_empty() {
        child.arg(id);
    }
    match child
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code())
    {
        Some(0) => Ok(Outcome::Done),
        Some(2) => Ok(Outcome::Cancelled),
        _ => Err("키링 요청에 실패했습니다".into()),
    }
}

pub fn execute(action: Action, id: &str) -> Reply {
    let result = match action {
        Action::Refresh => Ok(Outcome::Done),
        Action::Chat(_) => keyhub::set_chat(id).map(|_| Outcome::Done),
        Action::Translation(_) => keyhub::set_translation(id).map(|_| Outcome::Done),
        Action::Login(_) => keyhub::login(id).map(|_| Outcome::Done),
        Action::AddKey(_) | Action::ReplaceKey(_) => manage("set", id),
        Action::RemoveKey(_) => manage("delete", id),
        Action::Unlock => manage("unlock", ""),
    };
    Reply {
        result,
        snapshot: keyhub::snapshot(),
        keyring: credentials::status(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuzot_shell_common::keyhub::Provider;

    #[test]
    fn key_controls_follow_lock_and_configuration_even_if_cli_was_removed() {
        let mut hub = Hub::default();
        hub.snapshot.providers.push(Provider {
            id: "codex".into(),
            ..Provider::default()
        });
        assert!(!hub.available(Action::AddKey(0)));
        hub.keyring = Status::Locked;
        assert!(hub.available(Action::Unlock));
        assert!(!hub.available(Action::AddKey(0)));
        hub.keyring = Status::Ready(vec![]);
        assert!(hub.available(Action::AddKey(0)));
        assert!(!hub.available(Action::RemoveKey(0)));
        hub.keyring = Status::Ready(vec!["codex".into()]);
        assert!(!hub.available(Action::AddKey(0)));
        assert!(hub.available(Action::ReplaceKey(0)));
        assert_eq!(hub.start(Action::RemoveKey(0)).as_deref(), Some("codex"));
        assert!(!hub.available(Action::Refresh));
        assert!(!hub.finish(Reply {
            snapshot: hub.snapshot.clone(),
            keyring: hub.keyring.clone(),
            result: Ok(Outcome::Cancelled)
        }));
        assert!(hub.notice.is_none() && hub.available(Action::RemoveKey(0)));
    }

    #[test]
    fn only_confirmed_chat_changes_sync_and_busy_clicks_are_ignored() {
        let mut hub = Hub::default();
        hub.snapshot.chat = "codex".into();
        hub.snapshot.providers.push(Provider {
            id: "agy".into(),
            name: "Antigravity".into(),
            installed: false,
        });
        assert!(hub.start(Action::Login(0)).is_none());
        assert!(hub.start(Action::Chat(1)).is_none());
        hub.snapshot.providers[0].installed = true;
        assert_eq!(hub.start(Action::Chat(0)).as_deref(), Some("agy"));
        assert!(hub.start(Action::Login(0)).is_none());
        assert!(!hub.finish(Reply {
            snapshot: hub.snapshot.clone(),
            result: Err("연결 실패".into()),
            keyring: Status::Inactive,
        }));
        assert_eq!(hub.snapshot.chat, "codex");
        assert_eq!(hub.notice, Some(Err("연결 실패".into())));
        assert!(hub.start(Action::Login(0)).is_some());
        assert!(hub.start(Action::Login(0)).is_none());
        assert!(!hub.finish(Reply {
            snapshot: hub.snapshot.clone(),
            result: Ok(Outcome::Done),
            keyring: Status::Inactive,
        }));
        assert_eq!(hub.notice, Some(Ok(Action::Login(0))));
        assert!(hub.start(Action::Chat(0)).is_some());
        let mut snapshot = hub.snapshot.clone();
        snapshot.chat = "agy".into();
        assert!(hub.finish(Reply {
            snapshot,
            result: Ok(Outcome::Done),
            keyring: Status::Inactive,
        }));
        assert_eq!(hub.snapshot.chat, "agy");
    }
}
