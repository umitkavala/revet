//! Unit and integration tests for blast radius scoring and summary computation.

use revet_core::graph::{CodeGraph, Edge, EdgeKind, Node, NodeData, NodeKind};
use revet_core::{BlastRadiusSummary, ImpactAnalysis, RiskLevel};
use std::path::PathBuf;

// ── Helpers ──────────────────────────────────────────────────────────────────

fn func_node(name: &str, file: &str, line: usize) -> Node {
    Node::new(
        NodeKind::Function,
        name.to_string(),
        PathBuf::from(file),
        line,
        NodeData::Function {
            parameters: vec![],
            return_type: None,
        },
    )
}

fn func_node_with_param(name: &str, file: &str, line: usize) -> Node {
    Node::new(
        NodeKind::Function,
        name.to_string(),
        PathBuf::from(file),
        line,
        NodeData::Function {
            parameters: vec![revet_core::graph::Parameter {
                name: "x".to_string(),
                param_type: Some("int".to_string()),
                default_value: None,
            }],
            return_type: Some("int".to_string()),
        },
    )
}

/// Build a pair of graphs where `target` has its signature changed and `n_callers`
/// functions each call it. All callers live in the same module as the target
/// unless `cross_module` is true, in which case callers live in a different
/// top-level directory.
fn make_graphs_with_callers(
    n_callers: usize,
    cross_module: bool,
) -> (CodeGraph, CodeGraph, PathBuf) {
    let repo_root = PathBuf::from("/repo");
    let target_file = "/repo/src/target.py";

    let mut old_graph = CodeGraph::new(repo_root.clone());
    let old_target = old_graph.add_node(func_node("target", target_file, 1));
    for i in 0..n_callers {
        let caller_file = if cross_module {
            format!("/repo/other/caller_{}.py", i)
        } else {
            format!("/repo/src/caller_{}.py", i)
        };
        let caller = old_graph.add_node(func_node(&format!("caller_{}", i), &caller_file, 10));
        old_graph.add_edge(caller, old_target, Edge::new(EdgeKind::Calls));
    }

    let mut new_graph = CodeGraph::new(repo_root.clone());
    let new_target = new_graph.add_node(func_node_with_param("target", target_file, 1));
    for i in 0..n_callers {
        let caller_file = if cross_module {
            format!("/repo/other/caller_{}.py", i)
        } else {
            format!("/repo/src/caller_{}.py", i)
        };
        let caller = new_graph.add_node(func_node(&format!("caller_{}", i), &caller_file, 10));
        new_graph.add_edge(caller, new_target, Edge::new(EdgeKind::Calls));
    }

    (old_graph, new_graph, repo_root)
}

fn blast_radius_for(n_callers: usize, cross_module: bool) -> BlastRadiusSummary {
    let (old_graph, new_graph, repo_root) = make_graphs_with_callers(n_callers, cross_module);
    let analysis = ImpactAnalysis::new(old_graph, new_graph);
    let report = analysis.analyze_impact();
    BlastRadiusSummary::from_impact_report(&report, analysis.new_graph(), &repo_root)
}

// ── Risk scoring boundary tests ───────────────────────────────────────────────

#[test]
fn test_risk_low_at_boundary_5() {
    let br = blast_radius_for(5, false);
    assert_eq!(br.risk, RiskLevel::Low, "5 sites, no boundary → LOW");
    assert_eq!(br.transitively_affected, 5);
    assert!(!br.crosses_module_boundary);
}

#[test]
fn test_risk_medium_at_boundary_6() {
    let br = blast_radius_for(6, false);
    assert_eq!(br.risk, RiskLevel::Medium, "6 sites, no boundary → MEDIUM");
    assert_eq!(br.transitively_affected, 6);
}

#[test]
fn test_risk_medium_at_boundary_20() {
    let br = blast_radius_for(20, false);
    assert_eq!(br.risk, RiskLevel::Medium, "20 sites, no boundary → MEDIUM");
}

#[test]
fn test_risk_high_at_boundary_21() {
    let br = blast_radius_for(21, false);
    assert_eq!(br.risk, RiskLevel::High, "21 sites → HIGH");
}

#[test]
fn test_risk_medium_with_boundary_and_few_sites() {
    let br = blast_radius_for(3, true);
    assert_eq!(
        br.risk,
        RiskLevel::Medium,
        "3 sites + cross-module boundary → MEDIUM"
    );
    assert!(br.crosses_module_boundary);
}

#[test]
fn test_risk_low_with_zero_sites() {
    let br = blast_radius_for(0, false);
    // 0 callers, no boundary → LOW (but directly_modified may still be 1)
    assert_eq!(br.risk, RiskLevel::Low);
    assert_eq!(br.transitively_affected, 0);
}

#[test]
fn test_risk_medium_with_boundary_and_20_sites() {
    let br = blast_radius_for(20, true);
    assert_eq!(
        br.risk,
        RiskLevel::Medium,
        "20 sites + boundary → MEDIUM (≤ 20 stays MEDIUM)"
    );
}

#[test]
fn test_risk_high_with_21_sites_and_boundary() {
    let br = blast_radius_for(21, true);
    assert_eq!(br.risk, RiskLevel::High, "21 sites → HIGH regardless of boundary");
}

// ── affected_files count ──────────────────────────────────────────────────────

#[test]
fn test_affected_files_count() {
    // 3 callers in 3 distinct files
    let br = blast_radius_for(3, false);
    assert_eq!(br.affected_files, 3, "each caller in its own file");
}

#[test]
fn test_affected_files_cross_module() {
    let br = blast_radius_for(5, true);
    assert_eq!(br.affected_files, 5);
    assert!(br.crosses_module_boundary);
    assert_eq!(br.cross_module_crossings, 1); // 1 changed symbol crosses
}

// ── Integration: fixture repo with 1, 10, and 50 call sites ──────────────────

#[test]
fn integration_1_caller_is_low() {
    let br = blast_radius_for(1, false);
    assert_eq!(br.risk, RiskLevel::Low);
    assert_eq!(br.directly_modified, 1);
    assert_eq!(br.transitively_affected, 1);
    assert_eq!(br.affected_files, 1);
}

#[test]
fn integration_10_callers_is_medium() {
    let br = blast_radius_for(10, false);
    assert_eq!(br.risk, RiskLevel::Medium);
    assert_eq!(br.transitively_affected, 10);
    assert_eq!(br.affected_files, 10);
}

#[test]
fn integration_50_callers_is_high() {
    let br = blast_radius_for(50, false);
    assert_eq!(br.risk, RiskLevel::High);
    assert_eq!(br.transitively_affected, 50);
    assert_eq!(br.affected_files, 50);
}

// ── JSON serialization field names ────────────────────────────────────────────

#[test]
fn test_json_field_names() {
    let br = blast_radius_for(10, true);
    let json = serde_json::to_string(&br).unwrap();
    // Must use spec-defined names
    assert!(
        json.contains("\"directly_modified_symbols\""),
        "json must have directly_modified_symbols"
    );
    assert!(
        json.contains("\"transitively_affected_call_sites\""),
        "json must have transitively_affected_call_sites"
    );
    assert!(
        json.contains("\"affected_files\""),
        "json must have affected_files"
    );
    assert!(
        json.contains("\"crosses_module_boundary\""),
        "json must have crosses_module_boundary"
    );
    assert!(
        json.contains("\"risk_score\""),
        "json must have risk_score"
    );
}

// ── crosses_module_boundary boolean ──────────────────────────────────────────

#[test]
fn test_crosses_module_boundary_false_when_same_module() {
    let br = blast_radius_for(5, false);
    assert!(!br.crosses_module_boundary);
    assert_eq!(br.cross_module_crossings, 0);
}

#[test]
fn test_crosses_module_boundary_true_when_different_module() {
    let br = blast_radius_for(1, true);
    assert!(br.crosses_module_boundary);
    assert!(br.cross_module_crossings > 0);
}
