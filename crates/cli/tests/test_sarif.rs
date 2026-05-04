use revet_cli::output::sarif::build_sarif_log;
use revet_core::{BlastRadiusSummary, Finding, RiskLevel, Severity};
use std::path::{Path, PathBuf};

fn make_finding(id: &str, severity: Severity, message: &str, file: &str, line: usize) -> Finding {
    Finding {
        id: id.to_string(),
        severity,
        message: message.to_string(),
        file: PathBuf::from(file),
        line,
        affected_dependents: 0,
        suggestion: None,
        fix_kind: None,
        ..Default::default()
    }
}

fn make_blast_radius(affected: usize, files: usize, crosses: bool) -> BlastRadiusSummary {
    BlastRadiusSummary {
        directly_modified: 1,
        transitively_affected: affected,
        affected_files: files,
        crosses_module_boundary: crosses,
        cross_module_crossings: if crosses { 1 } else { 0 },
        risk: if affected > 20 {
            RiskLevel::High
        } else if affected > 5 || crosses {
            RiskLevel::Medium
        } else {
            RiskLevel::Low
        },
    }
}

#[test]
fn test_empty_findings() {
    let log = build_sarif_log(&[], Path::new("/repo"), None);
    assert_eq!(log.version, "2.1.0");
    assert_eq!(log.runs.len(), 1);
    assert!(log.runs[0].results.is_empty());
    assert!(log.runs[0].tool.driver.rules.is_empty());

    let json = serde_json::to_string_pretty(&log).unwrap();
    assert!(json.contains("\"version\": \"2.1.0\""));
}

#[test]
fn test_single_finding() {
    let findings = vec![make_finding(
        "SEC-001",
        Severity::Error,
        "Hardcoded AWS key",
        "/repo/src/config.py",
        42,
    )];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    assert_eq!(log.runs[0].results.len(), 1);
    let result = &log.runs[0].results[0];
    assert_eq!(result.rule_id, "SEC");
    assert_eq!(result.level, "error");
    assert_eq!(result.message.text, "Hardcoded AWS key");
    assert_eq!(
        result.locations[0].physical_location.artifact_location.uri,
        "src/config.py"
    );
    assert_eq!(result.locations[0].physical_location.region.start_line, 42);
}

#[test]
fn test_severity_mapping() {
    let findings = vec![
        make_finding("SEC-001", Severity::Error, "err", "/repo/a.py", 1),
        make_finding("SEC-002", Severity::Warning, "warn", "/repo/b.py", 2),
        make_finding("SEC-003", Severity::Info, "info", "/repo/c.py", 3),
    ];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    assert_eq!(log.runs[0].results[0].level, "error");
    assert_eq!(log.runs[0].results[1].level, "warning");
    assert_eq!(log.runs[0].results[2].level, "note");
}

#[test]
fn test_rules_deduplication() {
    let findings = vec![
        make_finding("SEC-001", Severity::Error, "a", "/repo/a.py", 1),
        make_finding("SEC-002", Severity::Warning, "b", "/repo/b.py", 2),
        make_finding("SQL-001", Severity::Error, "c", "/repo/c.py", 3),
        make_finding("SEC-003", Severity::Info, "d", "/repo/d.py", 4),
        make_finding("SQL-002", Severity::Warning, "e", "/repo/e.py", 5),
    ];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    assert_eq!(log.runs[0].tool.driver.rules.len(), 2);
    assert_eq!(log.runs[0].tool.driver.rules[0].id, "SEC");
    assert_eq!(log.runs[0].tool.driver.rules[1].id, "SQL");
}

#[test]
fn test_file_path_normalization() {
    let findings = vec![make_finding(
        "IMPACT-001",
        Severity::Warning,
        "change",
        "/home/user/project/src/lib/utils.rs",
        10,
    )];
    let log = build_sarif_log(&findings, Path::new("/home/user/project"), None);

    assert_eq!(
        log.runs[0].results[0].locations[0]
            .physical_location
            .artifact_location
            .uri,
        "src/lib/utils.rs"
    );
    assert_eq!(
        log.runs[0].results[0].locations[0]
            .physical_location
            .artifact_location
            .uri_base_id,
        "%SRCROOT%"
    );
}

#[test]
fn test_rule_index_matches() {
    let findings = vec![
        make_finding("ML-001", Severity::Warning, "a", "/repo/a.py", 1),
        make_finding("SEC-001", Severity::Error, "b", "/repo/b.py", 2),
        make_finding("ML-002", Severity::Info, "c", "/repo/c.py", 3),
    ];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    // BTreeMap ordering: ML=0, SEC=1
    let rules = &log.runs[0].tool.driver.rules;
    assert_eq!(rules[0].id, "ML");
    assert_eq!(rules[1].id, "SEC");

    assert_eq!(log.runs[0].results[0].rule_index, 0); // ML
    assert_eq!(log.runs[0].results[1].rule_index, 1); // SEC
    assert_eq!(log.runs[0].results[2].rule_index, 0); // ML
}

#[test]
fn test_roundtrip_serialization() {
    use revet_cli::output::sarif::SarifLog;

    let findings = vec![
        make_finding(
            "SEC-001",
            Severity::Error,
            "secret found",
            "/repo/src/main.rs",
            15,
        ),
        make_finding(
            "SQL-001",
            Severity::Warning,
            "sql issue",
            "/repo/src/db.rs",
            30,
        ),
    ];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    let json = serde_json::to_string_pretty(&log).unwrap();
    let deserialized: SarifLog = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.version, "2.1.0");
    assert_eq!(deserialized.runs.len(), 1);
    assert_eq!(deserialized.runs[0].results.len(), 2);
    assert_eq!(deserialized.runs[0].tool.driver.rules.len(), 2);
    assert_eq!(deserialized.runs[0].results[0].rule_id, "SEC");
    assert_eq!(deserialized.runs[0].results[1].rule_id, "SQL");
}

#[test]
fn test_empty_file_path_produces_no_location() {
    // Findings with no associated file (e.g. repo-level graph findings) must
    // not emit an empty artifactLocation.uri, which is invalid SARIF and
    // causes "locationFromSarifResult: expected artifact location" in consumers.
    let findings = vec![Finding {
        id: "IMPACT-001".to_string(),
        severity: Severity::Warning,
        message: "repo-level finding".to_string(),
        file: PathBuf::new(), // empty — no file associated
        line: 0,
        affected_dependents: 3,
        ..Default::default()
    }];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    assert!(
        log.runs[0].results.is_empty(),
        "empty file path must produce no SARIF result (skipped entirely to avoid invalid empty URI)"
    );
}

#[test]
fn test_unknown_prefix() {
    let findings = vec![make_finding(
        "CUSTOM-001",
        Severity::Info,
        "custom finding",
        "/repo/file.txt",
        1,
    )];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);

    assert_eq!(log.runs[0].tool.driver.rules[0].id, "CUSTOM");
    assert_eq!(
        log.runs[0].tool.driver.rules[0].short_description.text,
        "Code review finding"
    );
}

// ── Blast radius in SARIF ──────────────────────────────────────────────────────

#[test]
fn test_sarif_without_blast_radius_has_no_properties() {
    let log = build_sarif_log(&[], Path::new("/repo"), None);
    assert!(
        log.runs[0].properties.is_none(),
        "run.properties must be absent when no blast radius is provided"
    );
    // Verify no \"properties\" key appears in serialized JSON
    let json = serde_json::to_string_pretty(&log).unwrap();
    assert!(
        !json.contains("\"properties\""),
        "serialized SARIF must not have properties key when absent"
    );
}

#[test]
fn test_sarif_with_blast_radius_has_properties() {
    let br = make_blast_radius(14, 6, true);
    let log = build_sarif_log(&[], Path::new("/repo"), Some(&br));

    let props = log.runs[0]
        .properties
        .as_ref()
        .expect("run.properties must be present when blast radius is provided");

    assert_eq!(props.blast_radius.directly_modified, 1);
    assert_eq!(props.blast_radius.transitively_affected, 14);
    assert_eq!(props.blast_radius.affected_files, 6);
    assert!(props.blast_radius.crosses_module_boundary);
    assert_eq!(props.blast_radius.risk, RiskLevel::Medium);
}

#[test]
fn test_sarif_blast_radius_json_structure() {
    let br = make_blast_radius(25, 8, false);
    let log = build_sarif_log(&[], Path::new("/repo"), Some(&br));
    let json = serde_json::to_string_pretty(&log).unwrap();

    // run.properties.blastRadius must appear in the serialized output
    assert!(json.contains("\"blastRadius\""), "must have blastRadius key");
    assert!(
        json.contains("\"directly_modified_symbols\""),
        "must use spec field name"
    );
    assert!(
        json.contains("\"transitively_affected_call_sites\""),
        "must use spec field name"
    );
    assert!(json.contains("\"affected_files\""), "must have affected_files");
    assert!(
        json.contains("\"crosses_module_boundary\""),
        "must have crosses_module_boundary"
    );
    assert!(json.contains("\"risk_score\""), "must use spec field name");
    assert!(json.contains("\"HIGH\""), "25 sites → HIGH");
}

#[test]
fn test_sarif_blast_radius_roundtrip() {
    use revet_cli::output::sarif::SarifLog;

    let br = make_blast_radius(10, 4, false);
    let log = build_sarif_log(&[], Path::new("/repo"), Some(&br));
    let json = serde_json::to_string_pretty(&log).unwrap();
    let deserialized: SarifLog = serde_json::from_str(&json).unwrap();

    let props = deserialized.runs[0]
        .properties
        .as_ref()
        .expect("properties must survive roundtrip");
    assert_eq!(props.blast_radius.transitively_affected, 10);
    assert_eq!(props.blast_radius.affected_files, 4);
    assert_eq!(props.blast_radius.risk, RiskLevel::Medium);
}

#[test]
fn test_existing_sarif_consumers_unaffected() {
    // When no blast radius is provided, the SARIF output is schema-compatible
    // with what was produced before this feature was added.
    let findings = vec![make_finding(
        "SEC-001",
        Severity::Error,
        "test",
        "/repo/main.rs",
        1,
    )];
    let log = build_sarif_log(&findings, Path::new("/repo"), None);
    let json = serde_json::to_string_pretty(&log).unwrap();

    // Must have the required SARIF fields
    assert!(json.contains("\"$schema\""));
    assert!(json.contains("\"version\": \"2.1.0\""));
    assert!(json.contains("\"runs\""));
    // Must NOT have the extension property bag (no blast radius provided)
    assert!(!json.contains("\"properties\""));
}
