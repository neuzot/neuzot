//! Architectural invariant evaluator built on `guppy::graph::cargo::CargoSet`.
//!
//! Each package is resolved independently with Cargo's V2 resolver on the host
//! platform (`include_dev = false`), preventing cross-workspace feature
//! unification false positives while explicitly separating operational (`normal`)
//! and build (`build`) dependencies from `dev` dependencies.

use crate::rules::Rules;
use guppy::{
    PackageId,
    graph::{
        BuildTargetId, DependencyDirection, PackageGraph, PackageMetadata,
        cargo::{CargoOptions, CargoResolverVersion, CargoSet},
        feature::StandardFeatures,
    },
    platform::PlatformSpec,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub rule: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub headless_count: usize,
    pub ui_allowed_count: usize,
    pub violations: Vec<Violation>,
}

impl Report {
    pub fn is_ok(&self) -> bool {
        self.violations.is_empty()
    }
}

fn is_operational_package(pkg: &PackageMetadata<'_>) -> bool {
    pkg.build_targets()
        .any(|target| !matches!(target.id(), BuildTargetId::Test(_)))
}

fn has_binary_target(pkg: &PackageMetadata<'_>) -> bool {
    pkg.build_targets()
        .any(|target| matches!(target.id(), BuildTargetId::Binary(_)))
}

fn build_cargo_options() -> Result<CargoOptions<'static>, String> {
    let platform = PlatformSpec::build_target()
        .map_err(|err| format!("failed to detect host target platform: {err}"))?;
    let mut opts = CargoOptions::new();
    opts.set_resolver(CargoResolverVersion::V2)
        .set_include_dev(false)
        .set_platform(platform);
    Ok(opts)
}

fn resolve_package<'g>(
    graph: &'g PackageGraph,
    pkg_id: &'g PackageId,
    opts: &CargoOptions<'g>,
) -> Result<CargoSet<'g>, String> {
    let initials = graph
        .resolve_ids([pkg_id])
        .map_err(|err| format!("failed to resolve package id {pkg_id}: {err}"))?
        .to_feature_set(StandardFeatures::Default);
    let features_only = graph
        .resolve_none()
        .to_feature_set(StandardFeatures::None);
    CargoSet::new(initials, features_only, opts)
        .map_err(|err| format!("failed to build CargoSet for {pkg_id}: {err}"))
}

/// Find the shortest dependency chain from `root` to `target` across the
/// resolved operational (`normal`) and `build` links of `cargo_set`.
fn shortest_path(
    graph: &PackageGraph,
    cargo_set: &CargoSet<'_>,
    root: &PackageId,
    target: &PackageId,
) -> Option<String> {
    let mut adj: HashMap<&PackageId, Vec<(&PackageId, &'static str)>> = HashMap::new();
    for link in cargo_set.target_links() {
        adj.entry(link.from().id())
            .or_default()
            .push((link.to().id(), "normal"));
    }
    for link in cargo_set.build_dep_links() {
        adj.entry(link.from().id())
            .or_default()
            .push((link.to().id(), "build"));
    }
    for link in cargo_set.proc_macro_links() {
        adj.entry(link.from().id())
            .or_default()
            .push((link.to().id(), "proc-macro"));
    }
    for link in cargo_set.host_links() {
        adj.entry(link.from().id())
            .or_default()
            .push((link.to().id(), "host"));
    }

    let mut visited: BTreeSet<&PackageId> = BTreeSet::new();
    let mut prev: HashMap<&PackageId, (&PackageId, &'static str)> = HashMap::new();
    let mut queue = VecDeque::new();
    visited.insert(root);
    queue.push_back(root);

    while let Some(cur) = queue.pop_front() {
        if cur == target {
            let mut steps = Vec::new();
            let mut node = cur;
            while let Some(&(parent, kind)) = prev.get(node) {
                let name = graph.metadata(node).map_or("?", |m| m.name());
                steps.push(format!("-[{kind}]-> {name}"));
                node = parent;
            }
            steps.reverse();
            let root_name = graph.metadata(root).map_or("?", |m| m.name());
            return Some(format!("{root_name} {}", steps.join(" ")));
        }
        if let Some(edges) = adj.get(cur) {
            for &(next, kind) in edges {
                if visited.insert(next) {
                    prev.insert(next, (cur, kind));
                    queue.push_back(next);
                }
            }
        }
    }
    None
}

/// Collect all resolved packages in `cargo_set` (`target` normal + `host` build/proc-macro)
/// mapped by crate name to package IDs, excluding `root` itself.
fn resolved_crates<'g>(
    cargo_set: &'g CargoSet<'g>,
    root: &'g PackageId,
) -> BTreeMap<&'g str, Vec<&'g PackageId>> {
    let mut map: BTreeMap<&'g str, Vec<&'g PackageId>> = BTreeMap::new();
    for (_, feature_set) in cargo_set.all_features() {
        for pkg in feature_set.packages_with_features(DependencyDirection::Forward) {
            let id = pkg.package().id();
            if id == root {
                continue;
            }
            let ids = map.entry(pkg.package().name()).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    map
}

/// Collect direct operational (`normal`) and `build` dependency crate names of `root`.
fn direct_normal_and_build_deps<'g>(
    cargo_set: &'g CargoSet<'g>,
    root: &'g PackageId,
) -> BTreeMap<&'g str, BTreeSet<&'static str>> {
    let mut deps: BTreeMap<&'g str, BTreeSet<&'static str>> = BTreeMap::new();
    for link in cargo_set.target_links() {
        if link.from().id() == root {
            deps.entry(link.to().name()).or_default().insert("normal");
        }
    }
    for link in cargo_set.proc_macro_links() {
        if link.from().id() == root {
            deps.entry(link.to().name()).or_default().insert("normal");
        }
    }
    for link in cargo_set.build_dep_links() {
        if link.from().id() == root {
            deps.entry(link.to().name()).or_default().insert("build");
        }
    }
    deps
}

pub fn check_workspace(graph: &PackageGraph, rules: &Rules) -> Result<Report, String> {
    let mut violations = Vec::new();
    let workspace = graph.workspace();
    let ws_by_name: BTreeMap<&str, PackageMetadata<'_>> = workspace
        .iter()
        .map(|pkg| (pkg.name(), pkg))
        .collect();

    if ws_by_name.is_empty() {
        return Err("workspace contains no member packages".into());
    }

    // 0. Every package explicitly named in rules must exist in workspace_members.
    for name in rules.referenced_packages() {
        if !ws_by_name.contains_key(name) {
            violations.push(Violation {
                rule: "missing-package".into(),
                message: format!("{name} is not in workspace_members"),
            });
        }
    }
    if !violations.is_empty() {
        return Ok(Report {
            headless_count: 0,
            ui_allowed_count: rules.ui_allowed.len(),
            violations,
        });
    }

    let opts = build_cargo_options()?;
    let ui_allowed: BTreeSet<&str> = rules.ui_allowed.iter().copied().collect();
    let headless_forbidden: BTreeSet<&str> = rules.headless_forbidden.iter().copied().collect();
    let bin_ids: BTreeSet<&PackageId> = ws_by_name
        .values()
        .filter(|pkg| has_binary_target(pkg))
        .map(|pkg| pkg.id())
        .collect();

    // Resolve each operational workspace package once with its own default features.
    let mut resolved: BTreeMap<&str, CargoSet<'_>> = BTreeMap::new();
    for (&name, pkg) in &ws_by_name {
        if !is_operational_package(pkg) {
            continue;
        }
        resolved.insert(name, resolve_package(graph, pkg.id(), &opts)?);
    }

    // 1. No bin -> bin dependency via operational (normal) or build edges (dev excluded).
    for (&name, cargo_set) in &resolved {
        let pkg = ws_by_name[name];
        if !bin_ids.contains(pkg.id()) {
            continue;
        }
        for (_, feature_set) in cargo_set.all_features() {
            for dep in feature_set.packages_with_features(DependencyDirection::Forward) {
                let dep_id = dep.package().id();
                if dep_id != pkg.id() && bin_ids.contains(dep_id) {
                    let chain = shortest_path(graph, cargo_set, pkg.id(), dep_id)
                        .unwrap_or_else(|| format!("{name} -> {}", dep.package().name()));
                    violations.push(Violation {
                        rule: "bin-to-bin".into(),
                        message: format!(
                            "{name} reaches binary package {} via normal/build deps ({chain})",
                            dep.package().name()
                        ),
                    });
                }
            }
        }
    }

    // 2. Core leaf / contract direct normal+build dependency allowlists.
    for rule in &rules.direct_allowlists {
        let pkg = ws_by_name[rule.package];
        let cargo_set = &resolved[rule.package];
        let allowed: BTreeSet<&str> = rule.allowed_direct_deps.iter().copied().collect();
        let direct = direct_normal_and_build_deps(cargo_set, pkg.id());
        let unexpected: Vec<String> = direct
            .into_iter()
            .filter(|(dep, _)| !allowed.contains(dep))
            .map(|(dep, kinds)| {
                let joined: Vec<&str> = kinds.into_iter().collect();
                format!("{dep} ({})", joined.join("+"))
            })
            .collect();
        if !unexpected.is_empty() {
            violations.push(Violation {
                rule: format!("contract-deps({})", rule.package),
                message: format!(
                    "unexpected default normal/build dep: {}",
                    unexpected.join(", ")
                ),
            });
        }
    }

    // 3. Default-OFF feature guards.
    for rule in &rules.features_off {
        let pkg = ws_by_name[rule.package];
        let cargo_set = &resolved[rule.package];
        let mut active: BTreeSet<&str> = BTreeSet::new();
        for (_, feature_set) in cargo_set.all_features() {
            if let Ok(Some(list)) = feature_set.features_for(pkg.id()) {
                active.extend(list.named_features());
            }
        }
        for &feat in rule.forbidden_default_features {
            if active.contains(feat) {
                violations.push(Violation {
                    rule: format!("default-feature({})", rule.package),
                    message: format!("feature '{feat}' must stay OFF by default"),
                });
            }
        }
    }

    // 4. All non-UI operational packages are automatically checked as headless.
    let mut headless_count = 0usize;
    for (&name, cargo_set) in &resolved {
        if ui_allowed.contains(name) {
            continue;
        }
        headless_count += 1;
        let pkg = ws_by_name[name];
        let crates = resolved_crates(cargo_set, pkg.id());
        for (&dep_name, dep_ids) in &crates {
            if headless_forbidden.contains(dep_name) {
                let chain = dep_ids
                    .first()
                    .and_then(|id| shortest_path(graph, cargo_set, pkg.id(), id))
                    .unwrap_or_else(|| format!("{name} -> {dep_name}"));
                violations.push(Violation {
                    rule: format!("headless-ui({name})"),
                    message: format!(
                        "UI/GPU/Wayland crate '{dep_name}' leaked into headless normal/build graph ({chain})"
                    ),
                });
            }
        }
    }

    // 5. Targeted forbidden-crate rules (default optional leakage, non-GPU overlays, etc.).
    for rule in &rules.forbidden_trees {
        let forbidden: BTreeSet<&str> = rule.forbidden_crates.iter().copied().collect();
        for &pkg_name in rule.packages {
            let pkg = ws_by_name[pkg_name];
            let cargo_set = &resolved[pkg_name];
            let crates = resolved_crates(cargo_set, pkg.id());
            for (&dep_name, dep_ids) in &crates {
                if forbidden.contains(dep_name) {
                    let chain = dep_ids
                        .first()
                        .and_then(|id| shortest_path(graph, cargo_set, pkg.id(), id))
                        .unwrap_or_else(|| format!("{pkg_name} -> {dep_name}"));
                    violations.push(Violation {
                        rule: format!("{}({pkg_name})", rule.label),
                        message: format!(
                            "forbidden normal/build dep '{dep_name}' ({chain})"
                        ),
                    });
                }
            }
        }
    }

    // Deduplicate identical violations cleanly.
    let mut seen = BTreeSet::new();
    violations.retain(|v| seen.insert((v.rule.clone(), v.message.clone())));

    Ok(Report {
        headless_count,
        ui_allowed_count: rules.ui_allowed.len(),
        violations,
    })
}
