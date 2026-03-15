//! End-to-end call-graph and ImpactAnalysis integration tests (rvt-56).
//!
//! Each test builds two `CodeGraph`s (old / new) from temp files via
//! `ParserDispatcher::parse_files_parallel`, then runs `ImpactAnalysis` and
//! asserts that the expected callers and transitive callers are reported.

use revet_core::graph::{EdgeKind, NodeKind};
use revet_core::{ImpactAnalysis, ParserDispatcher};
use std::path::PathBuf;
use tempfile::TempDir;

fn write(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, content).unwrap();
    path
}

// ── Python ────────────────────────────────────────────────────────────────────

/// Signature change on `compute` (int → float parameter) should be detected
/// as a breaking change with `run` in service.py as a direct dependent.
#[test]
fn test_python_impact_detects_signature_change_and_caller() {
    let dispatcher = ParserDispatcher::new();

    // Old graph: compute(x: int) -> int
    let old_dir = TempDir::new().unwrap();
    let old_utils = write(
        &old_dir,
        "utils.py",
        "def compute(x: int) -> int:\n    return x\n",
    );
    let old_service = write(
        &old_dir,
        "service.py",
        "from utils import compute\n\ndef run():\n    return compute(5)\n",
    );
    let (old_graph, errs) =
        dispatcher.parse_files_parallel(&[old_utils, old_service], old_dir.path().to_path_buf());
    assert!(errs.is_empty(), "old graph parse errors: {:?}", errs);

    // New graph: compute(x: float) -> int  ← breaking parameter type change
    let new_dir = TempDir::new().unwrap();
    let new_utils = write(
        &new_dir,
        "utils.py",
        "def compute(x: float) -> int:\n    return int(x)\n",
    );
    let new_service = write(
        &new_dir,
        "service.py",
        "from utils import compute\n\ndef run():\n    return compute(5)\n",
    );
    let (new_graph, errs) =
        dispatcher.parse_files_parallel(&[new_utils, new_service], new_dir.path().to_path_buf());
    assert!(errs.is_empty(), "new graph parse errors: {:?}", errs);

    let analysis = ImpactAnalysis::new(old_graph, new_graph);
    let report = analysis.analyze_impact();

    // `compute` should appear as a changed node
    let compute_change = report.changes.iter().find(|c| {
        analysis
            .new_graph()
            .node(c.node_id)
            .map(|n| n.name() == "compute")
            .unwrap_or(false)
    });
    assert!(
        compute_change.is_some(),
        "expected `compute` in impact changes"
    );

    let change = compute_change.unwrap();

    // `run` in service.py should be a direct dependent
    let direct_names: Vec<&str> = change
        .direct_dependents
        .iter()
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();

    assert!(
        direct_names.contains(&"run"),
        "expected `run` as direct dependent of `compute`; got {:?}",
        direct_names
    );
}

/// Transitive callers: alpha → beta → compute (cross-file).
/// Changing `compute`'s signature should surface both `beta` (direct) and
/// `alpha` (transitive) in the impact report.
#[test]
fn test_python_impact_transitive_callers() {
    let dispatcher = ParserDispatcher::new();

    let old_dir = TempDir::new().unwrap();
    let old_utils = write(
        &old_dir,
        "utils.py",
        "def compute(x: int) -> int:\n    return x\n",
    );
    let old_svc = write(
        &old_dir,
        "service.py",
        "from utils import compute\n\ndef beta():\n    return compute(1)\n\ndef alpha():\n    return beta()\n",
    );
    let (old_graph, errs) =
        dispatcher.parse_files_parallel(&[old_utils, old_svc], old_dir.path().to_path_buf());
    assert!(errs.is_empty(), "old: {:?}", errs);

    let new_dir = TempDir::new().unwrap();
    let new_utils = write(
        &new_dir,
        "utils.py",
        "def compute(x: float) -> int:\n    return int(x)\n",
    );
    let new_svc = write(
        &new_dir,
        "service.py",
        "from utils import compute\n\ndef beta():\n    return compute(1)\n\ndef alpha():\n    return beta()\n",
    );
    let (new_graph, errs) =
        dispatcher.parse_files_parallel(&[new_utils, new_svc], new_dir.path().to_path_buf());
    assert!(errs.is_empty(), "new: {:?}", errs);

    let analysis = ImpactAnalysis::new(old_graph, new_graph).with_depth(5);
    let report = analysis.analyze_impact();

    let compute_change = report.changes.iter().find(|c| {
        analysis
            .new_graph()
            .node(c.node_id)
            .map(|n| n.name() == "compute")
            .unwrap_or(false)
    });
    assert!(compute_change.is_some(), "expected `compute` in changes");
    let change = compute_change.unwrap();

    let direct_names: Vec<&str> = change
        .direct_dependents
        .iter()
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();
    assert!(
        direct_names.contains(&"beta"),
        "`beta` should be a direct dependent; got {:?}",
        direct_names
    );

    let transitive_names: Vec<&str> = change
        .transitive_dependents
        .iter()
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();
    assert!(
        transitive_names.contains(&"alpha"),
        "`alpha` should be a transitive dependent; got {:?}",
        transitive_names
    );
}

// ── Rust ──────────────────────────────────────────────────────────────────────

/// `use utils::process; fn caller() { process(42); }` — signature change on
/// `process` (i32 → i64) should surface `caller` as a direct dependent.
#[test]
fn test_rust_impact_detects_signature_change_and_caller() {
    let dispatcher = ParserDispatcher::new();

    let old_dir = TempDir::new().unwrap();
    let old_utils = write(
        &old_dir,
        "utils.rs",
        "pub fn process(x: i32) -> i32 { x }\n",
    );
    let old_caller = write(
        &old_dir,
        "caller.rs",
        "use utils::process;\n\npub fn caller_a() -> i32 {\n    process(42)\n}\n",
    );
    let (old_graph, errs) =
        dispatcher.parse_files_parallel(&[old_utils, old_caller], old_dir.path().to_path_buf());
    assert!(errs.is_empty(), "old: {:?}", errs);

    let new_dir = TempDir::new().unwrap();
    let new_utils = write(
        &new_dir,
        "utils.rs",
        "pub fn process(x: i64) -> i64 { x }\n",
    );
    let new_caller = write(
        &new_dir,
        "caller.rs",
        "use utils::process;\n\npub fn caller_a() -> i32 {\n    process(42)\n}\n",
    );
    let (new_graph, errs) =
        dispatcher.parse_files_parallel(&[new_utils, new_caller], new_dir.path().to_path_buf());
    assert!(errs.is_empty(), "new: {:?}", errs);

    let analysis = ImpactAnalysis::new(old_graph, new_graph);
    let report = analysis.analyze_impact();

    let process_change = report.changes.iter().find(|c| {
        analysis
            .new_graph()
            .node(c.node_id)
            .map(|n| n.name() == "process")
            .unwrap_or(false)
    });
    assert!(
        process_change.is_some(),
        "expected `process` in impact changes"
    );

    let change = process_change.unwrap();
    let direct_names: Vec<&str> = change
        .direct_dependents
        .iter()
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();

    assert!(
        direct_names.contains(&"caller_a"),
        "expected `caller_a` as direct dependent; got {:?}",
        direct_names
    );
}

/// Rust two-hop chain: `caller_b` calls `caller_a` (same file), `caller_a`
/// calls `process` (cross-file). Changing `process` should surface `caller_b`
/// as a transitive dependent.
#[test]
fn test_rust_impact_transitive_callers_two_hop() {
    let dispatcher = ParserDispatcher::new();

    let old_dir = TempDir::new().unwrap();
    let old_utils = write(
        &old_dir,
        "utils.rs",
        "pub fn process(x: i32) -> i32 { x }\n",
    );
    let old_callers = write(
        &old_dir,
        "callers.rs",
        "use utils::process;\n\npub fn caller_a() -> i32 {\n    process(1)\n}\n\npub fn caller_b() -> i32 {\n    caller_a()\n}\n",
    );
    let (old_graph, errs) =
        dispatcher.parse_files_parallel(&[old_utils, old_callers], old_dir.path().to_path_buf());
    assert!(errs.is_empty(), "old: {:?}", errs);

    let new_dir = TempDir::new().unwrap();
    let new_utils = write(
        &new_dir,
        "utils.rs",
        "pub fn process(x: i64) -> i64 { x }\n",
    );
    let new_callers = write(
        &new_dir,
        "callers.rs",
        "use utils::process;\n\npub fn caller_a() -> i32 {\n    process(1)\n}\n\npub fn caller_b() -> i32 {\n    caller_a()\n}\n",
    );
    let (new_graph, errs) =
        dispatcher.parse_files_parallel(&[new_utils, new_callers], new_dir.path().to_path_buf());
    assert!(errs.is_empty(), "new: {:?}", errs);

    let analysis = ImpactAnalysis::new(old_graph, new_graph).with_depth(5);
    let report = analysis.analyze_impact();

    let process_change = report.changes.iter().find(|c| {
        analysis
            .new_graph()
            .node(c.node_id)
            .map(|n| n.name() == "process")
            .unwrap_or(false)
    });
    assert!(process_change.is_some(), "expected `process` in changes");
    let change = process_change.unwrap();

    // `caller_a` must be a direct dependent
    let direct_names: Vec<&str> = change
        .direct_dependents
        .iter()
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();
    assert!(
        direct_names.contains(&"caller_a"),
        "`caller_a` should be direct; got {:?}",
        direct_names
    );

    // `caller_b` must be a transitive dependent (it only calls `caller_a`)
    let all_deps: Vec<&str> = change
        .direct_dependents
        .iter()
        .chain(change.transitive_dependents.iter())
        .filter_map(|&id| analysis.new_graph().node(id))
        .map(|n| n.name())
        .collect();
    assert!(
        all_deps.contains(&"caller_b"),
        "`caller_b` should appear as transitive dependent; got {:?}",
        all_deps
    );
}

// ── Graph structure sanity ────────────────────────────────────────────────────

/// Verify that `parse_files_parallel` correctly builds Calls edges across
/// files for a 3-file Python chain (main → service → utils).
#[test]
fn test_python_three_file_call_chain_graph_structure() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "utils.py",
        "def compute(x: int) -> int:\n    return x\n",
    );
    let service = write(
        &dir,
        "service.py",
        "from utils import compute\n\ndef run():\n    return compute(5)\n",
    );
    let main = write(
        &dir,
        "main.py",
        "from service import run\n\ndef entry():\n    run()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errs) =
        dispatcher.parse_files_parallel(&[utils, service, main], dir.path().to_path_buf());
    assert!(errs.is_empty(), "errors: {:?}", errs);

    // run → compute (cross-file)
    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("`run` node missing");

    let calls_to_compute = graph.edges_from(run_id).any(|(target_id, e)| {
        matches!(e.kind(), EdgeKind::Calls)
            && graph
                .node(target_id)
                .map(|n| n.name() == "compute")
                .unwrap_or(false)
    });
    assert!(
        calls_to_compute,
        "`run` should have a Calls edge to `compute`"
    );

    // entry → run (cross-file)
    let entry_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "entry" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("`entry` node missing");

    let calls_to_run = graph.edges_from(entry_id).any(|(target_id, e)| {
        matches!(e.kind(), EdgeKind::Calls)
            && graph
                .node(target_id)
                .map(|n| n.name() == "run")
                .unwrap_or(false)
    });
    assert!(calls_to_run, "`entry` should have a Calls edge to `run`");
}

// ── Performance ───────────────────────────────────────────────────────────────

/// Parse the revet codebase itself and run impact analysis between two
/// identical graphs (no changes expected). Must complete in under 2 seconds.
#[test]
fn test_impact_analysis_performance_on_revet_source() {
    use std::time::Instant;

    // Locate the revet crates directory relative to this test file.
    // CARGO_MANIFEST_DIR points to crates/core.
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let workspace_root = std::path::Path::new(&manifest_dir)
        .parent() // crates/
        .and_then(|p| p.parent()) // workspace root
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    let crates_dir = workspace_root.join("crates");
    if !crates_dir.exists() {
        // Running outside the workspace — skip gracefully.
        return;
    }

    let dispatcher = ParserDispatcher::new();
    let files =
        revet_core::discover_files(&crates_dir, &["rs", "py", "ts", "js"], &[]).unwrap_or_default();
    if files.is_empty() {
        return;
    }

    let t0 = Instant::now();
    let (graph, _errs) = dispatcher.parse_files_parallel(&files, crates_dir.clone());
    let parse_elapsed = t0.elapsed();

    let t1 = Instant::now();
    // Use the same graph as both old and new — no changes, report should be empty.
    let analysis = ImpactAnalysis::new(graph.clone(), graph);
    let report = analysis.analyze_impact();
    let impact_elapsed = t1.elapsed();

    assert!(
        report.changes.is_empty(),
        "identical graphs should produce no changes"
    );
    assert!(
        impact_elapsed.as_secs_f64() < 2.0,
        "impact analysis took {:.2}s (parse: {:.2}s) — should be under 2s",
        impact_elapsed.as_secs_f64(),
        parse_elapsed.as_secs_f64(),
    );
}
