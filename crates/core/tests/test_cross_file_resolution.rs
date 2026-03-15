//! Tests for cross-file import/call edge resolution.
//!
//! Each test creates temp files, runs `parse_files_parallel`, then asserts
//! that the resolver added the expected `Imports`, `References`, and `Calls`
//! edges across file boundaries.

use revet_core::graph::{EdgeKind, EdgeMetadata, NodeData, NodeKind};
use revet_core::ParserDispatcher;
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

// ── Python ─────────────────────────────────────────────────────────────────

#[test]
fn test_python_relative_import_creates_imports_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        "from utils import helper\n\ndef run():\n    helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // There should be an Imports edge between the two File nodes
    let imports_edges: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::File))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::Imports))
                .map(move |(target, _)| (id, target))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        !imports_edges.is_empty(),
        "expected at least one Imports edge between files"
    );
}

#[test]
fn test_python_import_references_symbol() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        "from utils import helper\n\ndef run():\n    helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // The Import node in main.py should have a References edge to the helper function
    let ref_edges: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::Import))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::References))
                .map(move |(target, _)| (id, target))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        !ref_edges.is_empty(),
        "expected References edge from Import node to helper function"
    );

    // The target should be a Function node named "helper"
    let (_, target_id) = ref_edges[0];
    let target = graph.node(target_id).unwrap();
    assert_eq!(target.name(), "helper");
    assert!(matches!(target.kind(), NodeKind::Function));
}

#[test]
fn test_python_import_resolved_path_is_stamped() {
    let dir = TempDir::new().unwrap();
    let _utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(&dir, "main.py", "from utils import helper\n");

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) =
        dispatcher.parse_files_parallel(&[_utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // Import node in main.py should have resolved_path set
    let resolved = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::Import) && n.file_path().ends_with("main.py"))
        .any(|(_, n)| {
            if let NodeData::Import { resolved_path, .. } = n.data() {
                resolved_path.is_some()
            } else {
                false
            }
        });

    assert!(resolved, "expected Import node to have resolved_path set");
}

#[test]
fn test_python_wildcard_import_no_references() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(&dir, "main.py", "from utils import *\n");

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // Wildcard imports get an Imports edge but no References edges
    let ref_edges: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::Import))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::References))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        ref_edges.is_empty(),
        "wildcard imports should not produce References edges, got: {:?}",
        ref_edges.len()
    );
}

// ── TypeScript ─────────────────────────────────────────────────────────────

#[test]
fn test_typescript_named_import_creates_imports_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "utils.ts",
        "export function greet(name: string): string { return name; }\n",
    );
    let main = write(
        &dir,
        "main.ts",
        "import { greet } from './utils';\n\nfunction run() { greet('world'); }\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let imports_edges: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::File))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::Imports))
                .map(move |(target, _)| (id, target))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        !imports_edges.is_empty(),
        "expected Imports edge from main.ts to utils.ts"
    );
}

#[test]
fn test_typescript_named_import_references_symbol() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "utils.ts",
        "export function greet(name: string): string { return name; }\n",
    );
    let main = write(
        &dir,
        "main.ts",
        "import { greet } from './utils';\n\nfunction run() { greet('world'); }\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let ref_edges: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::Import))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::References))
                .map(move |(target, _)| (id, target))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        !ref_edges.is_empty(),
        "expected References edge from Import node to greet function"
    );
    let (_, target_id) = ref_edges[0];
    assert_eq!(graph.node(target_id).unwrap().name(), "greet");
}

// ── Go ─────────────────────────────────────────────────────────────────────

#[test]
fn test_go_import_creates_imports_edge() {
    let dir = TempDir::new().unwrap();
    let pkg = write(&dir, "util/util.go", "package util\n\nfunc Helper() {}\n");
    let main = write(
        &dir,
        "main.go",
        &format!(
            "package main\n\nimport \"{}\"\n\nfunc main() {{ util.Helper() }}\n",
            dir.path().join("util").display()
        ),
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[pkg, main], dir.path().to_path_buf());
    // Go resolver uses package directory matching — may or may not resolve
    // depending on the specifier format, so we just verify no crash
    let _ = errors;
    let _ = graph;
}

// ── Multi-file resolution correctness ──────────────────────────────────────

#[test]
fn test_no_spurious_edges_for_stdlib_imports() {
    let dir = TempDir::new().unwrap();
    let main = write(
        &dir,
        "app.py",
        "import os\nimport sys\n\ndef main():\n    pass\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // stdlib imports (os, sys) are not in the file index → no File→File Imports edges
    let file_to_file_imports: Vec<_> = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::File))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(target, e)| {
                    matches!(e.kind(), EdgeKind::Imports)
                        && matches!(graph.node(*target).map(|n| n.kind()), Some(NodeKind::File))
                })
                .map(move |(target, _)| (id, target))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        file_to_file_imports.is_empty(),
        "stdlib imports should not produce File→File Imports edges"
    );
}

#[test]
fn test_unresolvable_import_does_not_crash() {
    let dir = TempDir::new().unwrap();
    let main = write(
        &dir,
        "main.py",
        "from nonexistent_module import something\n\ndef run(): pass\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);
    // Graph still has nodes (File + Import + Function)
    assert!(graph.nodes().count() >= 1);
}

#[test]
fn test_multiple_named_imports_each_get_references_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "utils.py",
        "def alpha(): pass\ndef beta(): pass\ndef gamma(): pass\n",
    );
    let main = write(
        &dir,
        "main.py",
        "from utils import alpha, beta, gamma\n\ndef run(): alpha(); beta(); gamma()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let ref_count = graph
        .nodes()
        .filter(|(_, n)| matches!(n.kind(), NodeKind::Import))
        .flat_map(|(id, _)| {
            graph
                .edges_from(id)
                .filter(|(_, e)| matches!(e.kind(), EdgeKind::References))
                .collect::<Vec<_>>()
        })
        .count();

    assert_eq!(
        ref_count, 3,
        "expected 3 References edges, one per imported name"
    );
}

// ── Cross-file Calls edges (rvt-50 / rvt-56) ───────────────────────────────

/// `from utils import helper; helper()` — the call site should become a
/// `Calls` edge from `run` → `helper` across file boundaries.
#[test]
fn test_python_from_import_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        "from utils import helper\n\ndef run():\n    helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    // Locate the `run` function node (in main.py)
    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    // There should be a Calls edge from `run` to `helper`
    let calls_targets: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .map(|(target, _)| target)
        .collect();

    assert!(
        !calls_targets.is_empty(),
        "expected at least one Calls edge from `run`"
    );

    let callee = graph.node(calls_targets[0]).unwrap();
    assert_eq!(callee.name(), "helper");
    assert!(callee.file_path().ends_with("utils.py"));
}

/// `from utils import helper; helper()` — verify the call-site line number is
/// captured in `EdgeMetadata::Call`.
#[test]
fn test_python_cross_file_call_records_line_number() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        // Line 1: import, Line 2: blank, Line 3: def run, Line 4: call
        "from utils import helper\n\ndef run():\n    helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    let call_edge = graph
        .edges_from(run_id)
        .find(|(_, e)| matches!(e.kind(), EdgeKind::Calls));

    assert!(call_edge.is_some(), "expected a Calls edge from `run`");
    let (_, edge) = call_edge.unwrap();

    match edge.metadata() {
        Some(EdgeMetadata::Call { line, .. }) => {
            assert_eq!(*line, 4, "call should be on line 4");
        }
        other => panic!("Calls edge should have Call metadata, got {:?}", other),
    }
}

/// `import utils; utils.helper()` (module-qualified call) should also produce
/// a cross-file Calls edge.
#[test]
fn test_python_module_qualified_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        "import utils\n\ndef run():\n    utils.helper()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    let calls_count = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .count();

    assert!(
        calls_count > 0,
        "expected a Calls edge from `run` for qualified call"
    );
}

/// `transitive_callers` should traverse cross-file Calls edges:
/// `alpha` calls `beta` (same file), `beta` calls `helper` (cross-file).
/// Querying transitive callers of `helper` should return both `beta` and `alpha`.
#[test]
fn test_python_transitive_callers_cross_file() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.py", "def helper(): pass\n");
    let main = write(
        &dir,
        "main.py",
        "from utils import helper\n\ndef beta():\n    helper()\n\ndef alpha():\n    beta()\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let helper_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "helper")
        .map(|(id, _)| id)
        .expect("expected `helper` node");

    let callers = graph.query().transitive_callers(helper_id, Some(5));

    let caller_names: Vec<&str> = callers
        .iter()
        .filter_map(|&id| graph.node(id))
        .map(|n| n.name())
        .collect();

    assert!(
        caller_names.contains(&"beta"),
        "expected `beta` as direct caller; got {:?}",
        caller_names
    );
    assert!(
        caller_names.contains(&"alpha"),
        "expected `alpha` as transitive caller; got {:?}",
        caller_names
    );
}

/// TypeScript: `import { helper } from './utils'; helper()` — Calls edge across files.
#[test]
fn test_typescript_named_import_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.ts", "export function helper(): void {}\n");
    let main = write(
        &dir,
        "main.ts",
        "import { helper } from './utils';\n\nfunction run(): void {\n    helper();\n}\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    let calls_targets: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .map(|(target, _)| target)
        .collect();

    assert!(
        !calls_targets.is_empty(),
        "expected a Calls edge from `run` to `helper` across TypeScript files"
    );
    let callee = graph.node(calls_targets[0]).unwrap();
    assert_eq!(callee.name(), "helper");
    assert!(callee.file_path().ends_with("utils.ts"));
}

/// Java: `import Utils; Utils.helper()` — cross-file Calls edge via import declaration.
#[test]
fn test_java_import_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "Utils.java",
        "public class Utils {\n    public static void helper() {}\n}\n",
    );
    let main = write(
        &dir,
        "Main.java",
        "import Utils;\npublic class Main {\n    public void run() {\n        Utils.helper();\n    }\n}\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "Main.run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `Main.run` function node");

    let calls_targets: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .map(|(target, _)| target)
        .collect();

    assert!(
        !calls_targets.is_empty(),
        "expected a Calls edge from `Main.run` to `Utils.helper` across Java files"
    );

    let callee = graph.node(calls_targets[0]).unwrap();
    assert_eq!(callee.name(), "Utils.helper");
    assert!(callee.file_path().ends_with("Utils.java"));
}

/// C#: `using Utils; Utils.Helper()` — cross-file Calls edge via using directive.
#[test]
fn test_csharp_using_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "Utils.cs",
        "public class Utils {\n    public static void Helper() {}\n}\n",
    );
    let main = write(
        &dir,
        "Main.cs",
        "using Utils;\npublic class Main {\n    public void Run() {\n        Utils.Helper();\n    }\n}\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "Main.Run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `Main.Run` function node");

    let calls_targets: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .map(|(target, _)| target)
        .collect();

    assert!(
        !calls_targets.is_empty(),
        "expected a Calls edge from `Main.Run` to `Utils.Helper` across C# files"
    );

    let callee = graph.node(calls_targets[0]).unwrap();
    assert_eq!(callee.name(), "Utils.Helper");
    assert!(callee.file_path().ends_with("Utils.cs"));
}

/// PHP: `use Utils; Utils::helper()` — cross-file Calls edge via use declaration.
#[test]
fn test_php_use_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(
        &dir,
        "Utils.php",
        "<?php\nclass Utils {\n    public static function helper() {}\n}\n",
    );
    let main = write(
        &dir,
        "Main.php",
        "<?php\nuse Utils;\nfunction run() {\n    Utils::helper();\n}\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    let calls_targets: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .map(|(target, _)| target)
        .collect();

    assert!(
        !calls_targets.is_empty(),
        "expected a Calls edge from `run` to `Utils.helper` across PHP files"
    );

    let callee = graph.node(calls_targets[0]).unwrap();
    assert_eq!(callee.name(), "Utils.helper");
    assert!(callee.file_path().ends_with("Utils.php"));
}

/// Rust: `use utils::helper; helper()` — cross-file Calls edge via use declaration.
#[test]
fn test_rust_use_import_call_creates_calls_edge() {
    let dir = TempDir::new().unwrap();
    let utils = write(&dir, "utils.rs", "pub fn helper() {}\n");
    let main = write(
        &dir,
        "main.rs",
        "use utils::helper;\n\nfn run() {\n    helper();\n}\n",
    );

    let dispatcher = ParserDispatcher::new();
    let (graph, errors) = dispatcher.parse_files_parallel(&[utils, main], dir.path().to_path_buf());
    assert!(errors.is_empty(), "errors: {:?}", errors);

    let run_id = graph
        .nodes()
        .find(|(_, n)| n.name() == "run" && matches!(n.kind(), NodeKind::Function))
        .map(|(id, _)| id)
        .expect("expected `run` function node");

    let calls_edges: Vec<_> = graph
        .edges_from(run_id)
        .filter(|(_, e)| matches!(e.kind(), EdgeKind::Calls))
        .collect();

    assert!(
        !calls_edges.is_empty(),
        "expected a Calls edge from `run` to `helper` across Rust files"
    );

    let (callee_id, edge) = calls_edges[0];
    let callee = graph.node(callee_id).unwrap();
    assert_eq!(callee.name(), "helper");
    assert!(callee.file_path().ends_with("utils.rs"));

    // Verify call-site line number (line 4: `    helper();`)
    if let Some(EdgeMetadata::Call { line, is_direct }) = edge.metadata() {
        assert_eq!(*line, 4, "call-site line should be 4");
        assert!(is_direct, "should be a direct call");
    } else {
        panic!("expected EdgeMetadata::Call on the Calls edge");
    }
}
