//! Neuzot workspace architecture invariant verification (powered by `guppy`)
//! and dependency graph visualization (powered by `graphviz-rust`).
pub mod check;
pub mod render;
pub mod rules;

use guppy::{MetadataCommand, graph::PackageGraph};
use std::path::Path;

/// Load the workspace package and feature graph via Cargo's locked metadata.
pub fn load_graph(manifest_path: Option<&Path>) -> Result<PackageGraph, String> {
    let mut cmd = MetadataCommand::new();
    if let Some(path) = manifest_path {
        cmd.manifest_path(path);
    }
    cmd.other_options(["--locked".to_owned()]);
    cmd.build_graph()
        .map_err(|err| format!("failed to build guppy PackageGraph: {err}"))
}

#[cfg(test)]
mod tests;
