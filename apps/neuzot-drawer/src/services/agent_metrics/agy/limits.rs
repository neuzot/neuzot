//! Current AGY quotas are independent of the dashboard's history window.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgyUsage {
    pub model: Option<String>,
    pub gemini: Pool,
    pub third_party: Pool,
    pub loading: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pool {
    pub five_hours: Option<u8>,
    pub weekly: Option<u8>,
}

fn configured_model(bytes: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Settings {
        model: String,
    }
    let model = serde_json::from_slice::<Settings>(bytes).ok()?.model;
    (model.len() <= 256 && !model.trim().is_empty() && !model.contains(char::is_control))
        .then_some(model)
}

impl AgyUsage {
    fn read(home: &Path) -> Self {
        let settings = home.join(".gemini/antigravity-cli/settings.json");
        let model = fs::metadata(&settings)
            .ok()
            .filter(|m| m.is_file() && m.len() <= 1024 * 1024)
            .and_then(|_| fs::read(settings).ok())
            .and_then(|bytes| configured_model(&bytes));
        let mut usage = Self {
            model,
            ..Self::default()
        };
        if let Ok(output) = Command::new("/usr/bin/timeout")
            .args(["-k", "1", "12"])
            .arg(home.join(".local/bin/agy"))
            .args(["usage", "--json"])
            .env("HOME", home)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && output.status.success()
        {
            usage.parse_limits(&output.stdout);
        }
        usage
    }

    fn parse_limits(&mut self, bytes: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        if v["status"] != "SUCCESS" {
            return;
        }
        let Some(groups) = v["command"]["data"]["groups"].as_array() else {
            return;
        };
        for bucket in groups
            .iter()
            .filter_map(|g| g["buckets"].as_array())
            .flatten()
        {
            let Some(fraction) = bucket["remaining_fraction"]
                .as_f64()
                .filter(|f| (0.0..=1.0).contains(f))
            else {
                continue;
            };
            let left = Some((fraction * 100.).round() as u8);
            match bucket["id"].as_str() {
                Some("gemini-5h") => self.gemini.five_hours = left,
                Some("gemini-weekly") => self.gemini.weekly = left,
                Some("3p-5h") => self.third_party.five_hours = left,
                Some("3p-weekly") => self.third_party.weekly = left,
                _ => {}
            }
        }
    }
}

#[derive(Default)]
pub struct Probe {
    last: Option<Instant>,
    job: Option<JoinHandle<AgyUsage>>,
    usage: AgyUsage,
}

impl Probe {
    pub fn refresh(&mut self, home: &Path) {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        // The dashboard may have closed while the previous command was running.
        self.collect_ready();
        if self.job.is_some() {
            return;
        }
        let home = home.to_owned();
        self.last = Some(Instant::now());
        self.job = thread::Builder::new()
            .name("agy-usage".into())
            .spawn(move || AgyUsage::read(&home))
            .ok();
        if self.job.is_some() {
            self.usage.loading = true;
        } else {
            self.usage = AgyUsage::default();
        }
    }

    fn collect_ready(&mut self) {
        if self.job.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(job) = self.job.take()
        {
            self.usage = job.join().unwrap_or_default();
        }
    }

    pub fn snapshot(&mut self) -> AgyUsage {
        self.collect_ready();
        self.usage.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_keep_pools_separate_and_distinguish_zero_from_missing() {
        let mut usage = AgyUsage::default();
        usage.parse_limits(br#"{"status":"SUCCESS","command":{"data":{"groups":[
          {"buckets":[{"id":"3p-weekly","remaining_fraction":0},{"id":"3p-5h","remaining_fraction":1.2}]},
          {"buckets":[{"id":"gemini-5h","remaining_fraction":1},{"id":"gemini-weekly","remaining_fraction":0.627}]},
          {"buckets":[{"id":"other","remaining_fraction":0.9},{"id":"3p-5h","remaining_fraction":-0.1}]}
        ]}}}"#);
        assert_eq!(usage.gemini.five_hours, Some(100));
        assert_eq!(usage.gemini.weekly, Some(63));
        assert_eq!(usage.third_party.weekly, Some(0));
        assert_eq!(usage.third_party.five_hours, None);
        usage.parse_limits(
            br#"{"status":"SUCCESS","command":{"data":{"groups":[
          {"buckets":[{"id":"3p-5h","remaining_fraction":0.42}]}
        ]}}}"#,
        );
        assert_eq!(usage.third_party.five_hours, Some(42));
    }

    #[test]
    fn a_failed_probe_only_exposes_the_configured_model() {
        let mut usage = AgyUsage {
            model: configured_model(br#"{"model":"Gemini (High)","other":"ignored"}"#),
            ..AgyUsage::default()
        };
        usage.parse_limits(
            br#"{"status":"ERROR","command":{"data":{"groups":[
          {"buckets":[{"id":"3p-5h","remaining_fraction":1}]}
        ]}}}"#,
        );
        usage.parse_limits(b"broken");
        assert_eq!(usage.model.as_deref(), Some("Gemini (High)"));
        assert_eq!(usage.third_party, Pool::default());
        assert_eq!(configured_model(br#"{"model":" "}"#), None);
        assert_eq!(configured_model(br#"{"model":"bad\nname"}"#), None);
    }
}
