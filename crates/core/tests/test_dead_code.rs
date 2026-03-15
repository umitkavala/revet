//! Integration tests for diff-scoped dead code and orphan detection (rvt-70).
//!
//! These tests exercise the *graph preconditions* that the CLI's diff-scoped
//! dead-code check (`review.rs`) evaluates:
//!
//! - **New symbol, no callers** — symbol added in diff with zero incoming edges.
//! - **Deletion orphan** — a caller is removed from the new graph, leaving its
//!   callee with zero incoming `Calls` edges.
//! - **No false positive** — symbol with at least one caller is not an orphan.
//!
//! Static dead-code (UnusedExportsAnalyzer) scenarios are covered in
//! `test_graph_analyzers.rs`. The DEAD-NNN ID format is validated here via
//! `AnalyzerDispatcher::run_graph_analyzers`.

use revet_core::config::RevetConfig;
use revet_core::graph::{CodeGraph, Edge, EdgeKind, Node, NodeData, NodeId, NodeKind};
use revet_core::{AnalyzerDispatcher, ImpactAnalysis, ParserDispatcher};
use std::path::PathBuf;
use tempfile::TempDir;

// ── helpers ──────────────────────────────────────────────────────────────────

fn write(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, content).unwrap();
    path
}

fn make_function(name: &str, file: &str, line: usize, public: bool) -> Node {
    let mut node = Node::new(
        NodeKind::Function,
        name.to_string(),
        PathBuf::from(file),
        line,
        NodeData::Function {
            parameters: vec![],
            return_type: None,
        },
    );
    node.set_is_public(public);
    node
}

fn add_fn(graph: &mut CodeGraph, name: &str, file: &str, line: usize, public: bool) -> NodeId {
    graph.add_node(make_function(name, file, line, public))
}

fn dead_code_config() -> RevetConfig {
    let mut cfg = RevetConfig::default();
    cfg.modules.dead_code = true;
    cfg
}

// ── Scenario 3: deletion orphan (graph predicate) ────────────────────────────

/// When `caller` is removed in the new graph, `helper` should have zero
/// incoming Calls edges in the new graph — the condition the CLI uses to emit
/// a DEAD finding for the orphan.
#[test]
fn test_deletion_orphan_graph_predicate() {
    // Old graph: caller → helper
    let mut old_graph = CodeGraph::new(PathBuf::from("."));
    let old_caller = add_fn(&mut old_graph, "caller", "src/a.rs", 1, true);
    let old_helper = add_fn(&mut old_graph, "helper", "src/b.rs", 1, true);
    old_graph.add_edge(old_caller, old_helper, Edge::new(EdgeKind::Calls));

    // New graph: caller deleted, helper remains
    let mut new_graph = CodeGraph::new(PathBuf::from("."));
    let new_helper = add_fn(&mut new_graph, "helper", "src/b.rs", 1, true);
    // `caller` is NOT added to new_graph — it was deleted in the diff

    // ── Assertions ──────────────────────────────────────────────────────────

    // In old graph: helper has exactly one incoming Calls edge (from caller)
    let old_callers: Vec<_> = old_graph
        .edges_to(old_helper)
        .into_iter()
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .collect();
    assert_eq!(
        old_callers.len(),
        1,
        "helper should have 1 caller in old graph"
    );

    // In new graph: helper has ZERO incoming Calls edges — orphan condition
    let new_callers: Vec<_> = new_graph
        .edges_to(new_helper)
        .into_iter()
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .collect();
    assert!(
        new_callers.is_empty(),
        "helper should have 0 callers in new graph (orphan condition)"
    );

    // ImpactAnalysis: `caller` exists in old graph but not in new graph
    let analysis = ImpactAnalysis::new(old_graph, new_graph);
    let caller_in_old = analysis
        .old_graph()
        .nodes()
        .any(|(_, n)| n.name() == "caller");
    let caller_in_new = analysis
        .new_graph()
        .nodes()
        .any(|(_, n)| n.name() == "caller");
    assert!(caller_in_old, "`caller` must be in old graph");
    assert!(
        !caller_in_new,
        "`caller` must NOT be in new graph after deletion"
    );
}

/// End-to-end Python: `caller.py` calls `helper()`, then `caller` is removed.
/// The new graph should show `helper` with zero incoming Calls edges.
#[test]
fn test_python_deletion_orphan_graph_predicate() {
    let dispatcher = ParserDispatcher::new();

    // Old: both files present
    let old_dir = TempDir::new().unwrap();
    let old_helper = write(&old_dir, "helper.py", "def helper(): pass\n");
    let old_caller = write(
        &old_dir,
        "caller.py",
        "from helper import helper\n\ndef caller():\n    helper()\n",
    );
    let (old_graph, errs) =
        dispatcher.parse_files_parallel(&[old_helper, old_caller], old_dir.path().to_path_buf());
    assert!(errs.is_empty(), "old parse errors: {:?}", errs);

    // New: only helper.py (caller.py deleted)
    let new_dir = TempDir::new().unwrap();
    let new_helper = write(&new_dir, "helper.py", "def helper(): pass\n");
    let (new_graph, errs) =
        dispatcher.parse_files_parallel(&[new_helper], new_dir.path().to_path_buf());
    assert!(errs.is_empty(), "new parse errors: {:?}", errs);

    // In old graph: helper has a Calls edge from caller
    let old_helper_id = old_graph
        .nodes()
        .find(|(_, n)| n.name() == "helper" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("`helper` missing from old graph");

    let old_incoming_calls = old_graph
        .edges_to(old_helper_id)
        .into_iter()
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .count();
    assert!(
        old_incoming_calls > 0,
        "old graph: `helper` should have at least one caller"
    );

    // In new graph: helper has zero incoming Calls edges
    let new_helper_id = new_graph
        .nodes()
        .find(|(_, n)| n.name() == "helper" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("`helper` missing from new graph");

    let new_incoming_calls = new_graph
        .edges_to(new_helper_id)
        .into_iter()
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .count();
    assert_eq!(
        new_incoming_calls, 0,
        "new graph: `helper` should have 0 callers after caller.py is deleted"
    );
}

// ── DEAD-NNN ID counter ───────────────────────────────────────────────────────

/// Three unused public functions should receive sequentially numbered IDs:
/// DEAD-001, DEAD-002, DEAD-003.
#[test]
fn test_dead_nnn_ids_are_sequential() {
    let mut graph = CodeGraph::new(PathBuf::from("."));
    let file_id = graph.add_node(Node::new(
        NodeKind::File,
        "src/lib.rs".to_string(),
        PathBuf::from("src/lib.rs"),
        0,
        NodeData::File {
            language: "rust".to_string(),
        },
    ));

    for (name, line) in [("alpha", 1usize), ("beta", 5), ("gamma", 9)] {
        let func_id = add_fn(&mut graph, name, "src/lib.rs", line, true);
        graph.add_edge(file_id, func_id, Edge::new(EdgeKind::Contains));
    }

    let dispatcher = AnalyzerDispatcher::new();
    let findings = dispatcher.run_graph_analyzers(&graph, &dead_code_config());

    let mut dead_ids: Vec<&str> = findings
        .iter()
        .filter(|f| f.id.starts_with("DEAD"))
        .map(|f| f.id.as_str())
        .collect();
    dead_ids.sort();

    assert_eq!(
        dead_ids.len(),
        3,
        "expected 3 DEAD findings, got {:?}",
        dead_ids
    );
    assert_eq!(dead_ids[0], "DEAD-001");
    assert_eq!(dead_ids[1], "DEAD-002");
    assert_eq!(dead_ids[2], "DEAD-003");
}

// ── No false positive ─────────────────────────────────────────────────────────

/// A function that has at least one caller must NOT trigger the orphan
/// condition: `edges_to` returns a non-empty list.
#[test]
fn test_no_orphan_when_caller_exists_in_new_graph() {
    let mut new_graph = CodeGraph::new(PathBuf::from("."));
    let helper = add_fn(&mut new_graph, "helper", "src/b.rs", 1, true);
    let caller = add_fn(&mut new_graph, "caller", "src/a.rs", 1, true);
    new_graph.add_edge(caller, helper, Edge::new(EdgeKind::Calls));

    let incoming: Vec<_> = new_graph
        .edges_to(helper)
        .into_iter()
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .collect();

    assert!(
        !incoming.is_empty(),
        "`helper` has a caller — orphan condition must NOT be true"
    );
}

/// End-to-end: `caller.py` and `helper.py` both present in new graph.
/// `helper` should have a Calls edge from `caller`, so no orphan.
#[test]
fn test_python_no_orphan_when_caller_present() {
    let dir = TempDir::new().unwrap();
    let helper = write(&dir, "helper.py", "def helper(): pass\n");
    let caller = write(
        &dir,
        "caller.py",
        "from helper import helper\n\ndef caller():\n    helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errs) =
        dispatcher.parse_files_parallel(&[helper, caller], dir.path().to_path_buf());
    assert!(errs.is_empty(), "errors: {:?}", errs);

    let helper_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "helper" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("`helper` missing");

    let has_caller = graph
        .edges_to(helper_id)
        .into_iter()
        .any(|(_, e)| matches!(e.kind(), EdgeKind::Calls));

    assert!(
        has_caller,
        "`helper` should have at least one Calls edge — no orphan"
    );
}
