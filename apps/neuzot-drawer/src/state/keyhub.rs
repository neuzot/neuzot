mod browser;
pub use browser::Browser;

use neuzot_shell_common::keyhub::{
    self, Snapshot,
    credentials::{self, PersonalSummary, Status},
};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Personal,
    Providers,
    Applications,
    Browsers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Section(Section),
    Chat(usize),
    Translation(usize),
    Login(usize),
    AddKey(usize),
    ReplaceKey(usize),
    RemoveKey(usize),
    CreateVault,
    ImportKeys,
    UnlockVault,
    LockVault,
    ChangePassphrase,
    UnlockSystem,
    LockSystem,
    Accounts(Browser),
    SiteData(Browser),
    AddPassword,
    AddToken,
    EditItem(u64),
    ViewItem(u64),
    ViewPrevious(u64, u64),
    DeleteItem(u64),
}

impl Action {
    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Section(Section::Personal) => lang.pick("개인 금고", "Vault"),
            Self::Section(Section::Providers) => lang.pick("AI 도구", "AI tools"),
            Self::Section(Section::Applications) => lang.pick("앱 키링", "App keyring"),
            Self::Section(Section::Browsers) => lang.pick("브라우저 설정", "Browser settings"),
            Self::Accounts(_) => lang.pick("저장된 계정", "Saved logins"),
            Self::SiteData(_) => lang.pick("쿠키·사이트 데이터", "Cookies & site data"),
            Self::CreateVault => lang.pick("개인 금고 만들기", "Create personal vault"),
            Self::ImportKeys => lang.pick(
                "기존 AI 키를 복사해 금고 만들기",
                "Create vault and copy AI keys",
            ),
            Self::UnlockVault | Self::UnlockSystem => lang.pick("잠금 해제", "Unlock"),
            Self::LockVault | Self::LockSystem => lang.pick("잠그기", "Lock"),
            Self::ChangePassphrase => lang.pick("금고 암호 변경", "Change vault passphrase"),
            Self::AddPassword => lang.pick("비밀번호 추가", "Add password"),
            Self::AddToken => lang.pick("토큰 추가", "Add token"),
            Self::EditItem(_) => lang.pick("변경", "Update"),
            Self::ViewItem(_) => lang.pick("보기", "View"),
            Self::ViewPrevious(..) => lang.pick("이전 값 보기", "View previous"),
            Self::DeleteItem(_) => lang.pick("삭제", "Delete"),
            Self::Refresh => lang.pick("새로고침", "Refresh"),
            Self::Chat(_) => lang.pick("채팅", "Chat"),
            Self::Translation(_) => lang.pick("심층 번역", "Deep translation"),
            Self::Login(_) => lang.pick("로그인", "Log in"),
            Self::AddKey(_) => lang.pick("키 추가", "Add key"),
            Self::ReplaceKey(_) => lang.pick("키 변경", "Edit key"),
            Self::RemoveKey(_) => lang.pick("삭제", "Delete"),
        }
    }

    pub fn index(self) -> Option<usize> {
        match self {
            Self::Chat(i)
            | Self::Translation(i)
            | Self::Login(i)
            | Self::AddKey(i)
            | Self::ReplaceKey(i)
            | Self::RemoveKey(i) => Some(i),
            _ => None,
        }
    }

    pub fn item_id(self) -> Option<u64> {
        match self {
            Self::ViewItem(id)
            | Self::EditItem(id)
            | Self::DeleteItem(id)
            | Self::ViewPrevious(id, _) => Some(id),
            _ => None,
        }
    }

    pub fn opens_window(self) -> bool {
        !matches!(
            self,
            Self::Section(_)
                | Self::Refresh
                | Self::Translation(_)
                | Self::Chat(_)
                | Self::LockVault
                | Self::LockSystem
        )
    }
}

#[derive(Default)]
pub enum Details {
    #[default]
    None,
    Personal(Vec<PersonalSummary>),
    Applications(Vec<(String, String)>),
}

#[derive(Default)]
pub struct Stores {
    pub personal: Status,
    pub system: Status,
    pub details: Details,
}

impl Stores {
    pub fn ai(&self) -> &Status {
        match self.personal {
            Status::Inactive => &self.system,
            _ => &self.personal,
        }
    }

    pub fn create_action(&self) -> Option<Action> {
        if self.personal != Status::Inactive {
            return None;
        }
        match &self.system {
            Status::Ready(ids) if !ids.is_empty() => Some(Action::ImportKeys),
            Status::Ready(_) | Status::Inactive => Some(Action::CreateVault),
            Status::Locked => Some(Action::UnlockSystem),
            Status::Unavailable => None,
        }
    }

    pub fn personal_items(&self) -> Option<&[PersonalSummary]> {
        match &self.details {
            Details::Personal(items) if matches!(self.personal, Status::Ready(_)) => Some(items),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Hub {
    pub snapshot: Snapshot,
    pub stores: Stores,
    pub browsers: Vec<Browser>,
    pub visible: bool,
    pub invalidated: bool,
    pub section: Section,
    pub pending: Option<Action>,
    pub notice: Option<Result<Action, String>>,
}

pub struct Reply {
    pub snapshot: Snapshot,
    pub stores: Stores,
    pub browsers: Vec<Browser>,
    pub result: Result<Outcome, String>,
}

#[derive(PartialEq)]
pub enum Outcome {
    Done,
    Cancelled,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Hub {
    pub fn hide(&mut self) {
        self.visible = false;
        self.stores.details = Details::None;
    }

    pub fn invalidate(&mut self) {
        self.stores = Stores::default();
        self.notice = None;
        self.invalidated = self.pending.is_some();
        self.hide();
    }

    pub fn header_action(&self) -> Option<Action> {
        let system = match self.section {
            Section::Personal => false,
            Section::Applications => true,
            Section::Providers => self.stores.personal == Status::Inactive,
            Section::Browsers => return None,
        };
        let status = if system {
            &self.stores.system
        } else {
            &self.stores.personal
        };
        match status {
            Status::Locked => Some(if system {
                Action::UnlockSystem
            } else {
                Action::UnlockVault
            }),
            Status::Ready(_) if self.section != Section::Providers => Some(if system {
                Action::LockSystem
            } else {
                Action::LockVault
            }),
            _ => None,
        }
    }

    pub fn item(&self, id: u64) -> Option<&PersonalSummary> {
        self.stores
            .personal_items()?
            .iter()
            .find(|i| i.entry.id == id)
    }

    pub fn available(&self, action: Action) -> bool {
        if self.pending.is_some() {
            return false;
        }
        if let Some(id) = action.item_id() {
            let Some(item) = self.item(id) else {
                return false;
            };
            return self.section == Section::Personal
                && match action {
                    Action::ViewPrevious(_, version) => item
                        .previous
                        .iter()
                        .any(|p| p.revision == version && p.expires > now()),
                    _ => true,
                };
        }
        let Some(i) = action.index() else {
            return match action {
                Action::Refresh | Action::Section(_) => true,
                Action::Accounts(browser) | Action::SiteData(browser) => {
                    self.section == Section::Browsers && self.browsers.contains(&browser)
                }
                Action::AddPassword | Action::AddToken | Action::ChangePassphrase => {
                    self.section == Section::Personal && self.stores.personal_items().is_some()
                }
                _ => {
                    Some(action) == self.header_action()
                        || (self.section == Section::Personal
                            && Some(action) == self.stores.create_action())
                }
            };
        };
        if self.section != Section::Providers {
            return false;
        }
        let Some(p) = self.snapshot.providers.get(i) else {
            return false;
        };
        let keys = self.stores.ai();
        match action {
            Action::AddKey(_) => matches!(keys, Status::Ready(_)) && !keys.contains(&p.id),
            Action::ReplaceKey(_) | Action::RemoveKey(_) => keys.contains(&p.id),
            _ => p.installed,
        }
    }

    pub fn start(&mut self, action: Action) -> Option<String> {
        if !self.available(action) {
            return None;
        }
        let id = if let Some(id) = action.item_id() {
            let entry = &self.item(id)?.entry;
            format!("{}:{}", entry.id, entry.revision)
        } else if let Some(i) = action.index() {
            self.snapshot.providers.get(i)?.id.clone()
        } else {
            String::new()
        };
        if matches!(
            action,
            Action::Refresh | Action::LockVault | Action::LockSystem
        ) {
            self.stores.details = Details::None;
        }
        self.notice = None;
        self.pending = Some(action);
        Some(id)
    }

    pub fn finish(&mut self, reply: Reply) -> bool {
        let action = self.pending.take();
        self.snapshot = reply.snapshot;
        self.stores = reply.stores;
        self.browsers = reply.browsers;
        if self.invalidated {
            self.invalidated = false;
            self.stores = Stores::default();
            self.hide();
        } else if !self.visible {
            self.stores.details = Details::None;
        }
        let sync_chat =
            matches!(action, Some(Action::Chat(_))) && reply.result == Ok(Outcome::Done);
        self.notice = action.and_then(|a| match reply.result {
            Ok(Outcome::Cancelled) => None,
            other => Some(other.map(|_| a)),
        });
        sync_chat
    }
}

// Only wake the drawer on lock or service replacement. No calls to either
// service and no periodic reads while the drawer is closed.
pub fn watch_changes(wake: impl Fn() -> bool) -> zbus::Result<()> {
    use zbus::{
        MatchRule,
        blocking::{Connection, MessageIterator, fdo::DBusProxy},
        message::Type,
    };
    let conn = Connection::session()?;
    let bus = DBusProxy::new(&conn)?;
    let messages = MessageIterator::from(&conn);
    for name in [credentials::BUS, credentials::PERSONAL_BUS] {
        bus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .add_arg(name)?
                .build(),
        )?;
        bus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(name)?
                .path(credentials::OBJECT)?
                .interface("org.neuzot.KeyHub1")?
                .member("Locked")?
                .build(),
        )?;
    }
    for message in messages {
        let message = message?;
        if message.message_type() == Type::Signal && !wake() {
            break;
        }
    }
    Ok(())
}

fn manage(args: &[&str]) -> Result<Outcome, String> {
    let path = std::env::current_exe()
        .map_err(|_| "키허브를 찾을 수 없습니다")?
        .with_file_name("neuzot-keyhub");
    match Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code())
    {
        Some(0) => Ok(Outcome::Done),
        Some(2) => Ok(Outcome::Cancelled),
        _ => Err("키허브 요청을 완료하지 못했습니다".into()),
    }
}

pub fn execute(action: Action, id: &str, section: Section) -> Reply {
    let result = match action {
        Action::Section(_) | Action::Refresh => Ok(Outcome::Done),
        Action::Accounts(b) => b.open(false),
        Action::SiteData(b) => b.open(true),
        Action::AddPassword => manage(&["api", "personal", "add", "password"]),
        Action::AddToken => manage(&["api", "personal", "add", "token"]),
        Action::EditItem(_) => manage(&["api", "personal", "edit", id]),
        Action::ViewItem(_) => manage(&["api", "personal", "view", id]),
        Action::ViewPrevious(_, version) => {
            manage(&["api", "personal", "view", id, &version.to_string()])
        }
        Action::DeleteItem(_) => manage(&["api", "personal", "remove", id]),
        Action::Chat(_) => keyhub::set_chat(id).map(|_| Outcome::Done),
        Action::Translation(_) => keyhub::set_translation(id).map(|_| Outcome::Done),
        Action::Login(_) => keyhub::login(id).map(|_| Outcome::Done),
        Action::AddKey(_) | Action::ReplaceKey(_) => manage(&["api", "set", id]),
        Action::RemoveKey(_) => manage(&["api", "delete", id]),
        Action::CreateVault => manage(&["vault", "create"]),
        Action::ImportKeys => manage(&["vault", "create", "--import-api"]),
        Action::UnlockVault => manage(&["vault", "unlock"]),
        Action::LockVault => manage(&["vault", "lock"]),
        Action::ChangePassphrase => manage(&["vault", "change-passphrase"]),
        Action::UnlockSystem => manage(&["keyring", "unlock"]),
        Action::LockSystem => manage(&["keyring", "lock"]),
    };
    let personal = credentials::personal_status();
    let system = credentials::system_status();
    let details = match section {
        Section::Personal if matches!(personal, Status::Ready(_)) => {
            credentials::personal_endpoint()
                .ok()
                .and_then(|p| p.call("ListPersonal", &()).ok())
                .map(Details::Personal)
        }
        Section::Applications if matches!(system, Status::Ready(_)) => {
            credentials::system_manager()
                .ok()
                .and_then(|p| p.call("ListApplications", &()).ok())
                .map(Details::Applications)
        }
        _ => None,
    }
    .unwrap_or_default();
    Reply {
        browsers: Browser::installed(),
        stores: Stores {
            personal,
            system,
            details,
        },
        result,
        snapshot: keyhub::snapshot(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuzot_shell_common::keyhub::Provider;

    #[test]
    fn private_metadata_and_actions_never_follow_the_system_keyring() {
        let mut hub = Hub::default();
        hub.stores.system = Status::Ready(vec!["codex".into()]);
        assert!(hub.available(Action::ImportKeys));
        assert!(!hub.available(Action::CreateVault));
        assert!(!hub.available(Action::AddPassword));
        hub.stores.personal = Status::Locked;
        assert_eq!(hub.stores.ai(), &Status::Locked);
        assert!(hub.available(Action::UnlockVault));
        assert!(!hub.available(Action::ChangePassphrase));
        assert!(!hub.available(Action::LockSystem));
        hub.stores.personal = Status::Ready(vec![]);
        hub.stores.details = Details::Personal(vec![credentials::PersonalSummary {
            entry: credentials::Entry {
                id: 5,
                revision: 8,
                name: "Work".into(),
                account: "user".into(),
                site: "mail.example".into(),
                kind: "password".into(),
            },
            previous: vec![
                credentials::PasswordVersion {
                    revision: 6,
                    replaced: 10,
                    expires: 20,
                },
                credentials::PasswordVersion {
                    revision: 7,
                    replaced: now(),
                    expires: now() + 86400,
                },
            ],
        }]);
        assert!(!hub.available(Action::ViewPrevious(5, 6)));
        assert!(hub.available(Action::ChangePassphrase));
        assert!(Action::ChangePassphrase.opens_window());
        assert_eq!(
            hub.start(Action::ViewPrevious(5, 7)).as_deref(),
            Some("5:8")
        );
        hub.hide();
        assert!(hub.item(5).is_none());
    }

    #[test]
    fn key_controls_follow_lock_and_configuration_even_if_cli_was_removed() {
        let mut hub = Hub {
            section: Section::Providers,
            ..Hub::default()
        };
        hub.snapshot.providers.push(Provider {
            id: "codex".into(),
            ..Provider::default()
        });
        assert!(!hub.available(Action::AddKey(0)));
        hub.stores.personal = Status::Locked;
        assert!(hub.available(Action::UnlockVault));
        assert!(!hub.available(Action::AddKey(0)));
        hub.stores.personal = Status::Ready(vec![]);
        assert!(hub.available(Action::AddKey(0)));
        assert!(!hub.available(Action::RemoveKey(0)));
        hub.stores.personal = Status::Ready(vec!["codex".into()]);
        assert!(!hub.available(Action::AddKey(0)));
        assert!(hub.available(Action::ReplaceKey(0)));
        assert_eq!(hub.start(Action::RemoveKey(0)).as_deref(), Some("codex"));
        assert!(!hub.available(Action::Refresh));
        assert!(!hub.finish(Reply {
            browsers: vec![],
            snapshot: hub.snapshot.clone(),
            stores: Stores {
                personal: hub.stores.personal.clone(),
                ..Stores::default()
            },
            result: Ok(Outcome::Cancelled)
        }));
        assert!(hub.notice.is_none() && hub.available(Action::RemoveKey(0)));
    }

    #[test]
    fn only_confirmed_chat_changes_sync_and_busy_clicks_are_ignored() {
        let mut hub = Hub {
            section: Section::Providers,
            ..Hub::default()
        };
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
            browsers: vec![],
            snapshot: hub.snapshot.clone(),
            result: Err("연결 실패".into()),
            stores: Stores::default(),
        }));
        assert_eq!(hub.snapshot.chat, "codex");
        assert_eq!(hub.notice, Some(Err("연결 실패".into())));
        assert!(hub.start(Action::Login(0)).is_some());
        assert!(hub.start(Action::Login(0)).is_none());
        assert!(!hub.finish(Reply {
            browsers: vec![],
            snapshot: hub.snapshot.clone(),
            result: Ok(Outcome::Done),
            stores: Stores::default(),
        }));
        assert_eq!(hub.notice, Some(Ok(Action::Login(0))));
        assert!(hub.start(Action::Chat(0)).is_some());
        let mut snapshot = hub.snapshot.clone();
        snapshot.chat = "agy".into();
        assert!(hub.finish(Reply {
            browsers: vec![],
            snapshot,
            result: Ok(Outcome::Done),
            stores: Stores::default(),
        }));
        assert_eq!(hub.snapshot.chat, "agy");
    }
}
