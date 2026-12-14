use neuzot_shell_common::keyhub::{self, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Chat(usize),
    Translation(usize),
    Login(usize),
}

impl Action {
    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Refresh => lang.pick("새로고침", "Refresh"),
            Self::Chat(_) => lang.pick("채팅", "Chat"),
            Self::Translation(_) => lang.pick("심층 번역", "Deep translation"),
            Self::Login(_) => lang.pick("로그인", "Log in"),
        }
    }

    pub fn index(self) -> Option<usize> {
        match self {
            Self::Refresh => None,
            Self::Chat(i) | Self::Translation(i) | Self::Login(i) => Some(i),
        }
    }
}

#[derive(Default)]
pub struct Hub {
    pub snapshot: Snapshot,
    pub visible: bool,
    pub pending: Option<Action>,
    pub notice: Option<Result<Action, String>>,
}

pub struct Reply {
    pub snapshot: Snapshot,
    pub result: Result<(), String>,
}

impl Hub {
    pub fn start(&mut self, action: Action) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        let id = if let Some(i) = action.index() {
            let p = self.snapshot.providers.get(i)?;
            if !p.installed {
                return None;
            }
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
        let sync_chat = matches!(action, Some(Action::Chat(_))) && reply.result.is_ok();
        self.notice = action.map(|a| reply.result.map(|()| a));
        sync_chat
    }
}

pub fn execute(action: Action, id: &str) -> Reply {
    let result = match action {
        Action::Refresh => Ok(()),
        Action::Chat(_) => keyhub::set_chat(id),
        Action::Translation(_) => keyhub::set_translation(id),
        Action::Login(_) => keyhub::login(id),
    };
    Reply {
        result,
        snapshot: keyhub::snapshot(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuzot_shell_common::keyhub::Provider;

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
        }));
        assert_eq!(hub.snapshot.chat, "codex");
        assert_eq!(hub.notice, Some(Err("연결 실패".into())));
        assert!(hub.start(Action::Login(0)).is_some());
        assert!(hub.start(Action::Login(0)).is_none());
        assert!(!hub.finish(Reply {
            snapshot: hub.snapshot.clone(),
            result: Ok(())
        }));
        assert_eq!(hub.notice, Some(Ok(Action::Login(0))));
        assert!(hub.start(Action::Chat(0)).is_some());
        let mut snapshot = hub.snapshot.clone();
        snapshot.chat = "agy".into();
        assert!(hub.finish(Reply {
            snapshot,
            result: Ok(())
        }));
        assert_eq!(hub.snapshot.chat, "agy");
    }
}
