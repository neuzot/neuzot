//! Minimal Neuzot-specific architectural boundary rules.
//!
//! Rather than hardcoding dependency allowlists for all 50+ workspace packages,
//! only the small set of UI/display packages and core leaf contracts are named;
//! every other operational workspace package is automatically checked as headless.

#[derive(Debug, Clone)]
pub struct DirectAllowlist {
    pub package: &'static str,
    pub allowed_direct_deps: &'static [&'static str],
}

#[derive(Debug, Clone)]
pub struct FeatureOffRule {
    pub package: &'static str,
    pub forbidden_default_features: &'static [&'static str],
}

#[derive(Debug, Clone)]
pub struct ForbiddenTreeRule {
    pub label: &'static str,
    pub packages: &'static [&'static str],
    pub forbidden_crates: &'static [&'static str],
}

#[derive(Debug, Clone)]
pub struct Rules {
    /// Packages explicitly allowed to depend on UI, GPU, or Wayland display crates.
    pub ui_allowed: Vec<&'static str>,
    /// Additional packages that must always exist in workspace_members.
    pub required_extra: Vec<&'static str>,
    /// Core leaf/contract packages with explicit direct normal/build allowlists.
    pub direct_allowlists: Vec<DirectAllowlist>,
    /// Packages whose optional features must remain OFF under default features.
    pub features_off: Vec<FeatureOffRule>,
    /// Crates forbidden anywhere in headless packages' resolved normal/build graph.
    pub headless_forbidden: Vec<&'static str>,
    /// Additional targeted forbidden-crate rules on specific packages.
    pub forbidden_trees: Vec<ForbiddenTreeRule>,
}

/// Default Neuzot architecture rules aligned with `docs/neuzot-clean-architecture.md`.
pub fn neuzot_rules() -> Rules {
    Rules {
        ui_allowed: vec![
            // Compositor and Wayland system overlays
            "neuzot-comp",
            "neuzot-lock",
            "neuzot-notify",
            // UI hosts, dedicated windows, and UI toolkit core
            "neuzot-drawer",
            "neuzot-translate-popup",
            "neuzot-keyhub-prompt",
            "neuzot-polkit",
            "neuzot-portal",
            "neuzot-image-viewer",
            "neuzot-mouse",
            "neuzot-view-host",
            "neuzot-view-host-core",
            "neuzot-config-editor",
            "neuzot-ui",
        ],
        required_extra: vec!["neuzot-keyhub", "neuzot-agent-metrics"],
        direct_allowlists: vec![
            DirectAllowlist {
                package: "neuzot-settings-protocol",
                allowed_direct_deps: &["serde"],
            },
            DirectAllowlist {
                package: "neuzot-form-model",
                allowed_direct_deps: &[],
            },
            DirectAllowlist {
                package: "neuzot-proto",
                allowed_direct_deps: &["serde"],
            },
            DirectAllowlist {
                package: "neuzot-translation",
                allowed_direct_deps: &["serde", "serde_json"],
            },
            DirectAllowlist {
                package: "neuzot-llm",
                allowed_direct_deps: &["libc", "serde", "serde_json", "zeroize"],
            },
            DirectAllowlist {
                package: "neuzot-keyhub-client",
                allowed_direct_deps: &[
                    "neuzot-config",
                    "neuzot-llm",
                    "serde",
                    "serde_json",
                    "unicode-script",
                    "zbus",
                    "zeroize",
                ],
            },
            DirectAllowlist {
                package: "neuzot-translation-client",
                allowed_direct_deps: &[
                    "neuzot-config",
                    "neuzot-keyhub-client",
                    "neuzot-llm",
                    "neuzot-shell-common",
                    "neuzot-translation",
                    "neuzot-translation-protocol",
                    "serde",
                    "serde_json",
                ],
            },
        ],
        features_off: vec![
            FeatureOffRule {
                package: "neuzot-proto",
                forbidden_default_features: &["framing", "view"],
            },
            FeatureOffRule {
                package: "neuzot-shell-common",
                forbidden_default_features: &["ui"],
            },
            FeatureOffRule {
                package: "neuzot-translation-client",
                forbidden_default_features: &["ui", "service"],
            },
            FeatureOffRule {
                package: "neuzot-ui",
                forbidden_default_features: &["glass-renderer", "view-egui"],
            },
            FeatureOffRule {
                package: "neuzot-drawer",
                forbidden_default_features: &["forms", "trusted-review", "memo-projection"],
            },
            FeatureOffRule {
                package: "neuzot-ai-chat",
                forbidden_default_features: &["worker"],
            },
            FeatureOffRule {
                package: "neuzot-view-host",
                forbidden_default_features: &["window", "forms", "trusted-review"],
            },
        ],
        headless_forbidden: vec![
            "eframe",
            "egui",
            "wgpu",
            "glyphon",
            "smithay",
            "smithay-client-toolkit",
            "wayland-client",
            "wl-clipboard-rs",
            "neuzot-ui",
        ],
        forbidden_trees: vec![
            ForbiddenTreeRule {
                label: "settings-client",
                packages: &["neuzot-settings-client"],
                forbidden_crates: &["neuzot-comp-settings", "neuzot-settings", "neuzot-comp"],
            },
            ForbiddenTreeRule {
                label: "default-optional",
                packages: &["neuzot-proto"],
                forbidden_crates: &["rustix", "serde_json"],
            },
            ForbiddenTreeRule {
                label: "no-renderer",
                packages: &["neuzot-ui", "neuzot-view-host-core", "neuzot-view-host"],
                forbidden_crates: &[
                    "eframe",
                    "egui",
                    "wgpu",
                    "glyphon",
                    "smithay",
                    "smithay-client-toolkit",
                    "wayland-client",
                ],
            },
            ForbiddenTreeRule {
                label: "no-gpu",
                packages: &["neuzot-lock", "neuzot-notify"],
                forbidden_crates: &["eframe", "egui", "wgpu", "glyphon"],
            },
            ForbiddenTreeRule {
                label: "no-wgpu-glyphon",
                packages: &["neuzot-keyhub-prompt"],
                forbidden_crates: &["wgpu", "glyphon"],
            },
        ],
    }
}

impl Rules {
    /// Return every unique package name explicitly referenced by these rules.
    pub fn referenced_packages(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = Vec::new();
        let mut push = |name: &'static str| {
            if !names.contains(&name) {
                names.push(name);
            }
        };
        for &p in &self.ui_allowed {
            push(p);
        }
        for &p in &self.required_extra {
            push(p);
        }
        for rule in &self.direct_allowlists {
            push(rule.package);
        }
        for rule in &self.features_off {
            push(rule.package);
        }
        for rule in &self.forbidden_trees {
            for &p in rule.packages {
                push(p);
            }
        }
        names
    }
}
