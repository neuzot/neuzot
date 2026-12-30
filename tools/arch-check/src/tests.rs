use crate::{
    check::check_workspace,
    load_graph,
    render::{OutputFormat, render_graph},
    rules::{DirectAllowlist, FeatureOffRule, Rules, neuzot_rules},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn workspace_manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .join("Cargo.toml")
}

#[test]
fn live_workspace_passes_all_neuzot_invariants() {
    let graph = load_graph(Some(&workspace_manifest())).unwrap();
    let rules = neuzot_rules();
    let report = check_workspace(&graph, &rules).unwrap();
    assert!(
        report.is_ok(),
        "unexpected violations: {:?}",
        report.violations
    );
    assert!(report.headless_count >= 40);
    assert_eq!(report.ui_allowed_count, rules.ui_allowed.len());
}

#[test]
fn default_feature_rules_target_features_declared_by_the_package() {
    let graph = load_graph(Some(&workspace_manifest())).unwrap();
    for rule in neuzot_rules().features_off {
        let package = graph.workspace().member_by_name(rule.package).unwrap();
        for &feature in rule.forbidden_default_features {
            assert!(
                package.named_features().any(|name| name == feature),
                "{} does not declare {feature}",
                rule.package
            );
        }
    }
}

#[test]
fn missing_referenced_package_fails_loudly() {
    let graph = load_graph(Some(&workspace_manifest())).unwrap();
    let mut rules = neuzot_rules();
    rules.required_extra.push("neuzot-nonexistent-package");
    let report = check_workspace(&graph, &rules).unwrap();
    assert!(!report.is_ok());
    assert!(
        report.violations.iter().any(
            |v| v.rule == "missing-package" && v.message.contains("neuzot-nonexistent-package")
        )
    );
}

#[test]
fn headless_ui_leak_and_default_feature_and_contract_violations_are_detected() {
    let graph = load_graph(Some(&workspace_manifest())).unwrap();

    // Removing neuzot-drawer from ui_allowed exposes its UI/GPU/Wayland dependencies.
    let mut ui_rules = neuzot_rules();
    ui_rules.ui_allowed.retain(|&p| p != "neuzot-drawer");
    let ui_report = check_workspace(&graph, &ui_rules).unwrap();
    assert!(
        ui_report
            .violations
            .iter()
            .any(|v| v.rule == "headless-ui(neuzot-drawer)" && v.message.contains("wgpu"))
    );

    // Forbidding an active default feature (memo-fallback on neuzot-drawer) must fail.
    let mut feat_rules = neuzot_rules();
    feat_rules.features_off.push(FeatureOffRule {
        package: "neuzot-drawer",
        forbidden_default_features: &["memo-fallback"],
    });
    let feat_report = check_workspace(&graph, &feat_rules).unwrap();
    assert!(
        feat_report
            .violations
            .iter()
            .any(|v| v.rule == "default-feature(neuzot-drawer)"
                && v.message.contains("memo-fallback"))
    );

    // Tightening neuzot-llm's allowlist (removing zeroize) must catch the direct dep.
    let mut contract_rules = neuzot_rules();
    contract_rules.direct_allowlists = vec![DirectAllowlist {
        package: "neuzot-llm",
        allowed_direct_deps: &["libc", "serde", "serde_json"],
    }];
    let contract_report = check_workspace(&graph, &contract_rules).unwrap();
    assert!(
        contract_report
            .violations
            .iter()
            .any(|v| v.rule == "contract-deps(neuzot-llm)" && v.message.contains("zeroize"))
    );
}

fn synthetic_workspace(a_toml: &str, with_build_rs: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"b\", \"l\"]\n",
    )
    .unwrap();
    for name in ["a", "b", "l"] {
        fs::create_dir_all(root.join(name).join("src")).unwrap();
    }
    fs::write(
        root.join("b/Cargo.toml"),
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(root.join("b/src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("b/src/lib.rs"), "pub fn x() {}\n").unwrap();

    fs::write(
        root.join("l/Cargo.toml"),
        "[package]\nname = \"l\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nb = { path = \"../b\" }\n",
    )
    .unwrap();
    fs::write(root.join("l/src/lib.rs"), "pub fn y() { b::x(); }\n").unwrap();

    fs::write(root.join("a/Cargo.toml"), a_toml).unwrap();
    fs::write(root.join("a/src/main.rs"), "fn main() {}\n").unwrap();
    if with_build_rs {
        fs::write(root.join("a/build.rs"), "fn main() { b::x(); }\n").unwrap();
    }

    let status = Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn empty_rules() -> Rules {
    Rules {
        ui_allowed: vec![],
        required_extra: vec!["a", "b", "l"],
        direct_allowlists: vec![],
        features_off: vec![],
        headless_forbidden: vec![],
        forbidden_trees: vec![],
    }
}

#[test]
fn bin_to_bin_separates_normal_and_build_from_dev_dependencies() {
    // Transitive normal dep: a -> l -> b must fail.
    let normal_ws = synthetic_workspace(
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nl = { path = \"../l\" }\n",
        false,
    );
    let normal_graph = load_graph(Some(&normal_ws.path().join("Cargo.toml"))).unwrap();
    let normal_report = check_workspace(&normal_graph, &empty_rules()).unwrap();
    assert!(
        normal_report
            .violations
            .iter()
            .any(|v| v.rule == "bin-to-bin" && v.message.contains("a reaches binary package b"))
    );

    // Direct build dep: a -[build]-> b must fail.
    let build_ws = synthetic_workspace(
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[build-dependencies]\nb = { path = \"../b\" }\n",
        true,
    );
    let build_graph = load_graph(Some(&build_ws.path().join("Cargo.toml"))).unwrap();
    let build_report = check_workspace(&build_graph, &empty_rules()).unwrap();
    assert!(
        build_report
            .violations
            .iter()
            .any(|v| v.rule == "bin-to-bin" && v.message.contains("a reaches binary package b"))
    );

    // Dev dep only: a -[dev]-> b must NOT fail runtime/build invariant.
    let dev_ws = synthetic_workspace(
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nb = { path = \"../b\" }\n",
        false,
    );
    let dev_graph = load_graph(Some(&dev_ws.path().join("Cargo.toml"))).unwrap();
    let dev_report = check_workspace(&dev_graph, &empty_rules()).unwrap();
    assert!(
        dev_report.is_ok(),
        "dev-only dep should not violate runtime/build bin-to-bin: {:?}",
        dev_report.violations
    );
}

#[test]
fn graphviz_renders_valid_dot_and_svg_for_workspace() {
    let graph = load_graph(Some(&workspace_manifest())).unwrap();
    let rules = neuzot_rules();

    let dot_bytes = render_graph(&graph, &rules, OutputFormat::Dot, false).unwrap();
    let dot_text = String::from_utf8(dot_bytes).unwrap();
    assert!(dot_text.contains("digraph neuzot_architecture"));
    assert!(dot_text.contains("neuzot-drawer"));
    assert!(dot_text.contains("neuzot-keyhub-client"));
    // Validate syntax via graphviz-rust's own DOT parser.
    graphviz_rust::parse(&dot_text).expect("generated DOT must parse cleanly");

    let svg_bytes = render_graph(&graph, &rules, OutputFormat::Svg, false).unwrap();
    let svg_text = String::from_utf8(svg_bytes).unwrap();
    assert!(svg_text.contains("<svg"));
    assert!(svg_text.contains("neuzot-drawer") || svg_text.contains("neuzot&#45;drawer"));

    let png_bytes = render_graph(&graph, &rules, OutputFormat::Png, false).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}
