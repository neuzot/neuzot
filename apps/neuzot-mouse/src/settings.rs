//! Load on the event loop and publish one immutable snapshot per configuration.
//! The input thread only takes a snapshot when a button is pressed.

use std::sync::{Arc, LazyLock, RwLock};

use evdev::{AttributeSet, Key};
use neuzot_bindings::settings as bindings;
use neuzot_config::{Resolved, Roots};
use neuzot_pingdial::settings as pingdial;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub bindings: bindings::Settings,
    pub dial: pingdial::Settings,
}

static CURRENT: LazyLock<RwLock<Arc<Settings>>> = LazyLock::new(|| {
    #[cfg(not(test))]
    let initial = Settings::default();
    #[cfg(test)]
    let initial = defaults();
    RwLock::new(Arc::new(initial))
});

pub fn current() -> Arc<Settings> {
    Arc::clone(&CURRENT.read().unwrap())
}

/// Requested values (including pending shortcuts) stay separate from CURRENT.
#[derive(Default)]
pub struct Loader {
    roots: Option<Roots>,
    bindings: Resolved,
    dial: Resolved,
    issues: Vec<String>,
}

impl Loader {
    pub fn installed() -> Self {
        match Roots::installed() {
            Ok(roots) => Self::new(roots),
            Err(e) => {
                eprintln!("[neuzot-mouse] 설정 경로 오류, 기본 마우스 입력만 전달합니다. {e}");
                Self::default()
            }
        }
    }

    pub fn new(roots: Roots) -> Self {
        Self {
            roots: Some(roots),
            ..Self::default()
        }
    }

    pub fn reload(&mut self, registered: Option<&AttributeSet<Key>>) {
        let Some(roots) = &self.roots else { return };
        self.bindings = roots.load(bindings::RELATIVE_PATH, Some(&self.bindings));
        self.dial = roots.load(pingdial::RELATIVE_PATH, Some(&self.dial));

        let previous = current();
        let mut issues = self.bindings.issues.clone();
        issues.extend_from_slice(&self.dial.issues);
        let bindings = bindings::Settings::from_resolved(
            &self.bindings,
            Some(&previous.bindings),
            registered,
            &mut issues,
        );
        let dial = neuzot_pingdial::actions::dial_settings(&self.dial, &mut issues);
        let next = Settings { bindings, dial };
        if next != *previous {
            *CURRENT.write().unwrap() = Arc::new(next);
        }

        for issue in &issues {
            if !self.issues.contains(issue) {
                eprintln!("[neuzot-mouse] {issue}");
            }
        }
        self.issues = issues;
    }
}

#[cfg(test)]
pub(crate) fn defaults() -> Settings {
    use neuzot_config::resolve;
    let bindings = resolve(
        include_str!("../../../Input/Bindings/settings/mouse.json"),
        None,
        None,
        None,
    );
    let dial = resolve(
        include_str!("../../../Application/PingDial/settings/pingdial.json"),
        None,
        None,
        None,
    );
    let mut issues = Vec::new();
    let settings = Settings {
        bindings: bindings::Settings::from_resolved(&bindings, None, None, &mut issues),
        dial: pingdial::Settings::from_resolved(&dial, &mut issues),
    };
    assert!(bindings.issues.is_empty() && dial.issues.is_empty() && issues.is_empty());
    settings
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_side_hold_promotes_once_at_200ms() {
        use crate::chord::{ChordAction, SideChordMachine};
        use evdev::Key;
        use std::time::{Duration, Instant};
        let mut m = SideChordMachine::new();
        let now = Instant::now();
        let settings = super::current();
        m.on_side_down(now, settings.bindings.side_ms, &settings.bindings.mapping);
        assert!(m.on_tick(now + Duration::from_millis(199)).is_empty());
        assert_eq!(
            m.on_tick(now + Duration::from_millis(200)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert!(m.on_tick(now + Duration::from_millis(201)).is_empty());
        assert_eq!(
            m.release_all(),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
        assert!(m.release_all().is_empty());
    }
}
