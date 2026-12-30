//! Graphviz DOT / SVG / PNG workspace architecture visualization using
//! `guppy` (workspace edges) and `graphviz-rust` (typed DOT + `dot` renderer).

use crate::rules::Rules;
use dot_structures::{
    Attribute, Edge, EdgeTy, Graph, GraphAttributes, Id, Node, NodeId, Stmt, Subgraph, Vertex,
};
use graphviz_rust::{
    cmd::{CommandArg, Format},
    exec, print,
    printer::PrinterContext,
};
use guppy::graph::{BuildTargetId, PackageGraph, PackageMetadata};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Dot,
    Svg,
    Png,
}

impl OutputFormat {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "dot" => Ok(Self::Dot),
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            other => Err(format!(
                "unsupported format '{other}' (expected dot, svg, or png)"
            )),
        }
    }
}

fn quoted(value: &str) -> Id {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    Id::Escaped(format!("\"{escaped}\""))
}

fn attr(key: &str, value: &str) -> Attribute {
    Attribute(Id::Plain(key.to_owned()), quoted(value))
}

fn node_id(name: &str) -> NodeId {
    NodeId(quoted(name), None)
}

fn layer_of(pkg: &PackageMetadata<'_>) -> String {
    match pkg.source().workspace_path() {
        Some(path) => path
            .as_str()
            .split('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("Workspace")
            .to_owned(),
        None => "External".to_owned(),
    }
}

fn has_bin(pkg: &PackageMetadata<'_>) -> bool {
    pkg.build_targets()
        .any(|t| matches!(t.id(), BuildTargetId::Binary(_)))
}

fn is_test_only(pkg: &PackageMetadata<'_>) -> bool {
    !pkg.build_targets()
        .any(|t| !matches!(t.id(), BuildTargetId::Test(_)))
}

/// Build a layered Graphviz `Graph` representing workspace-internal dependencies.
pub fn build_dot_graph(graph: &PackageGraph, rules: &Rules, include_dev: bool) -> Graph {
    let ui_allowed: BTreeSet<&str> = rules.ui_allowed.iter().copied().collect();
    let workspace = graph.workspace();
    let mut layers: BTreeMap<String, Vec<PackageMetadata<'_>>> = BTreeMap::new();
    let mut included_names: BTreeSet<&str> = BTreeSet::new();

    for pkg in workspace.iter() {
        if !include_dev && is_test_only(&pkg) {
            continue;
        }
        included_names.insert(pkg.name());
        layers.entry(layer_of(&pkg)).or_default().push(pkg);
    }
    for pkgs in layers.values_mut() {
        pkgs.sort_by(|a, b| a.name().cmp(b.name()));
    }

    let mut stmts: Vec<Stmt> = vec![
        Stmt::GAttribute(GraphAttributes::Graph(vec![
            attr("rankdir", "LR"),
            attr("compound", "true"),
            attr("fontname", "sans-serif"),
            attr("pad", "0.3"),
            attr("nodesep", "0.25"),
            attr("ranksep", "0.6"),
        ])),
        Stmt::GAttribute(GraphAttributes::Node(vec![
            attr("fontname", "sans-serif"),
            attr("fontsize", "10"),
            attr("style", "filled"),
        ])),
        Stmt::GAttribute(GraphAttributes::Edge(vec![
            attr("fontname", "sans-serif"),
            attr("fontsize", "8"),
        ])),
    ];

    for (layer, pkgs) in &layers {
        let cluster_id = format!(
            "cluster_{}",
            layer
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        );
        let mut sub_stmts = vec![
            Stmt::Attribute(attr("label", layer)),
            Stmt::Attribute(attr("style", "rounded,filled")),
            Stmt::Attribute(attr("fillcolor", "#f8fafc")),
            Stmt::Attribute(attr("color", "#cbd5e1")),
        ];
        for pkg in pkgs {
            let is_ui = ui_allowed.contains(pkg.name());
            let shape = if has_bin(pkg) { "box" } else { "ellipse" };
            let (fill, border) = if is_test_only(pkg) {
                ("#fef3c7", "#d97706")
            } else if is_ui {
                ("#dbeafe", "#2563eb")
            } else {
                ("#dcfce7", "#16a34a")
            };
            sub_stmts.push(Stmt::Node(Node::new(
                node_id(pkg.name()),
                vec![
                    attr("shape", shape),
                    attr("fillcolor", fill),
                    attr("color", border),
                ],
            )));
        }
        stmts.push(Stmt::Subgraph(Subgraph {
            id: Id::Plain(cluster_id),
            stmts: sub_stmts,
        }));
    }

    // Add workspace-internal edges with explicit normal / build / dev styling.
    let mut emitted_edges: BTreeSet<(&str, &str, &'static str)> = BTreeSet::new();
    for pkg in workspace.iter() {
        if !included_names.contains(pkg.name()) {
            continue;
        }
        for link in pkg.direct_links() {
            let to = link.to();
            if !to.in_workspace() || !included_names.contains(to.name()) {
                continue;
            }
            let kinds = [
                (link.normal().is_present(), "normal", "solid", "#334155"),
                (link.build().is_present(), "build", "dashed", "#7c3aed"),
                (
                    include_dev && link.dev_only(),
                    "dev",
                    "dotted",
                    "#94a3b8",
                ),
            ];
            for (present, kind, style, color) in kinds {
                if present && emitted_edges.insert((pkg.name(), to.name(), kind)) {
                    stmts.push(Stmt::Edge(Edge {
                        ty: EdgeTy::Pair(
                            Vertex::N(node_id(pkg.name())),
                            Vertex::N(node_id(to.name())),
                        ),
                        attributes: vec![attr("style", style), attr("color", color)],
                    }));
                }
            }
        }
    }

    Graph::DiGraph {
        id: Id::Plain("neuzot_architecture".to_owned()),
        strict: true,
        stmts,
    }
}

/// Serialize or render the Graphviz workspace diagram in DOT, SVG, or PNG.
pub fn render_graph(
    graph: &PackageGraph,
    rules: &Rules,
    format: OutputFormat,
    include_dev: bool,
) -> Result<Vec<u8>, String> {
    let dot_graph = build_dot_graph(graph, rules, include_dev);
    let mut ctx = PrinterContext::default();
    match format {
        OutputFormat::Dot => Ok(print(dot_graph, &mut ctx).into_bytes()),
        OutputFormat::Svg => exec(dot_graph, &mut ctx, vec![CommandArg::Format(Format::Svg)])
            .map_err(|err| format!("graphviz dot (svg) failed: {err}")),
        OutputFormat::Png => exec(dot_graph, &mut ctx, vec![CommandArg::Format(Format::Png)])
            .map_err(|err| format!("graphviz dot (png) failed: {err}")),
    }
}
