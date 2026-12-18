//! Local standard-rate estimates in USD. A missing price is never a free call.
use super::Counts;
use serde_json::Value;
use std::{fs, path::Path, time::SystemTime};

#[derive(Default)]
pub(super) struct Prices {
    modified: Option<SystemTime>,
    document: Value,
}

impl Prices {
    pub fn refresh(&mut self, path: &Path) {
        let modified = fs::symlink_metadata(path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= 32 * 1024 * 1024)
            .and_then(|m| m.modified().ok());
        if self.modified == modified {
            return;
        }
        self.document = modified
            .and_then(|_| fs::read(path).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|mut table| table.get_mut("document").map(Value::take))
            .unwrap_or_default();
        self.modified = modified;
    }

    fn model(&self, key: &str) -> Option<&Value> {
        if let Some(entry) = self.document.get(key) {
            return Some(entry);
        }
        // AGY can append the selected reasoning level to the billing model.
        let base = [
            "-tiered-xhigh",
            "-tiered-high",
            "-tiered-medium",
            "-tiered-low",
            "-xhigh",
            "-high",
            "-medium",
            "-low",
        ]
        .into_iter()
        .find_map(|suffix| key.strip_suffix(suffix))
        .unwrap_or(key);
        if key.starts_with("gemini-") {
            self.document
                .get(format!("gemini/{key}"))
                .or_else(|| self.document.get(base))
                .or_else(|| self.document.get(format!("gemini/{base}")))
        } else if key.starts_with("claude-") {
            self.document
                .get(base)
                .or_else(|| self.document.get(format!("anthropic.{base}")))
        } else {
            None
        }
    }

    #[cfg(test)]
    pub fn estimate(&self, model: &str, counts: Counts) -> Option<f64> {
        Some(self.estimate_parts(model, counts)?.iter().sum())
    }

    /// Input, cache read, cache write and output all use the original context tier.
    pub fn estimate_parts(&self, model: &str, counts: Counts) -> Option<[f64; 4]> {
        let table = self.model(model)?;
        let context = counts.input + counts.read + counts.write;
        let mut cost = [0.; 4];
        for (component, (key, amount)) in cost.iter_mut().zip([
            ("input_cost_per_token", counts.input),
            ("cache_read_input_token_cost", counts.read),
            ("cache_creation_input_token_cost", counts.write),
            ("output_cost_per_token", counts.output),
        ]) {
            if amount == 0 {
                continue;
            }
            let mut price = table.get(key);
            for threshold in [128, 200, 272] {
                if context > threshold * 1000
                    && let Some(tier) = table.get(format!("{key}_above_{threshold}k_tokens"))
                {
                    price = Some(tier);
                }
            }
            *component = price?.as_f64().filter(|p| *p >= 0.)? * amount as f64;
        }
        cost.iter().sum::<f64>().is_finite().then_some(cost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn price_each_component_once_and_require_coverage() {
        let prices = Prices {
            document: serde_json::json!({
                "gpt-x": { "input_cost_per_token": 2, "cache_read_input_token_cost": 0.5,
                    "output_cost_per_token": 3, "output_cost_per_token_above_272k_tokens": 6 },
                "gemini/flash": { "input_cost_per_token": 1 },
                "gemini/gemini-x": { "input_cost_per_token": 2 },
                "anthropic.claude-opus-5-5": { "input_cost_per_token": 4 }
            }),
            modified: None,
        };
        let counts = Counts {
            input: 3,
            read: 10,
            write: 0,
            output: 2,
        };
        assert_eq!(prices.estimate("gpt-x", counts), Some(17.));
        assert_eq!(
            prices.estimate(
                "gpt-x",
                Counts {
                    read: 272000,
                    ..counts
                }
            ),
            Some(136018.)
        );
        assert_eq!(
            prices.estimate("gpt-x", Counts { write: 1, ..counts }),
            None
        );
        assert_eq!(
            prices.estimate(
                "gemini-x-tiered-high",
                Counts {
                    input: 5,
                    ..Default::default()
                }
            ),
            Some(10.)
        );
        assert_eq!(
            prices.estimate(
                "gemini-x-tiered-xhigh",
                Counts {
                    input: 5,
                    ..Default::default()
                }
            ),
            Some(10.)
        );
        assert_eq!(
            prices.estimate(
                "claude-opus-5-5-medium",
                Counts {
                    input: 3,
                    ..Default::default()
                }
            ),
            Some(12.)
        );
        assert_eq!(prices.estimate("unknown", counts), None);
    }
}
