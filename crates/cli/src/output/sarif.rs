//! SARIF 2.1.0 output formatter.
//!
//! Accumulates findings in memory and serialises the full SARIF document on
//! [`finalize`](super::OutputFormatter::finalize).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use revet_core::{BlastRadiusSummary, Finding, ReviewSummary, Severity, SuppressedFinding};

use super::OutputFormatter;

// ── SARIF 2.1.0 structs ──────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLog {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub version: String,
    pub runs: Vec<SarifRun>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRun {
    pub tool: SarifTool,
    pub results: Vec<SarifResult>,
    /// Extension property bag — carries blastRadius when available.
    /// Omitted when absent so existing SARIF consumers see no change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<SarifRunProperties>,
}

/// `run.properties` extension bag for revet-specific metadata.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRunProperties {
    pub blast_radius: BlastRadiusSummary,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifTool {
    pub driver: SarifDriver,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifDriver {
    pub name: String,
    pub semantic_version: String,
    pub information_uri: String,
    pub rules: Vec<SarifReportingDescriptor>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifReportingDescriptor {
    pub id: String,
    pub short_description: SarifMessage,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifResult {
    pub rule_id: String,
    pub rule_index: usize,
    pub level: String,
    pub message: SarifMessage,
    pub locations: Vec<SarifLocation>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub related_locations: Vec<SarifRelatedLocation>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifLocation {
    pub physical_location: SarifPhysicalLocation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRelatedLocation {
    pub id: usize,
    pub message: SarifMessage,
    pub physical_location: SarifPhysicalLocation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifPhysicalLocation {
    pub artifact_location: SarifArtifactLocation,
    pub region: SarifRegion,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifArtifactLocation {
    pub uri: String,
    pub uri_base_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifRegion {
    pub start_line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifMessage {
    pub text: String,
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn rule_description(prefix: &str) -> &'static str {
    match prefix {
        "SEC" => "Secret exposure detected",
        "SQL" => "SQL injection vulnerability",
        "CMD" => "Command injection vulnerability",
        "DESER" => "Insecure deserialization",
        "SSRF" => "Server-side request forgery",
        "PATH" => "Path traversal vulnerability",
        "LOG" => "Sensitive data in logs",
        "ML" => "ML pipeline anti-pattern",
        "INFRA" => "Infrastructure misconfiguration",
        "BREAKING" | "IMPACT" => "Breaking change impact",
        "PARSE" => "Parse error",
        "CYCLE" => "Circular import",
        "CMPLX" => "Excessive function complexity",
        "DEAD" => "Unused exported symbol",
        "DIMPORT" => "Dead import",
        "ENDPT" => "Hardcoded endpoint",
        "MAGIC" => "Magic number",
        "COV" => "Missing test coverage",
        _ => "Code review finding",
    }
}

fn severity_to_level(severity: &Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "note",
    }
}

fn extract_prefix(id: &str) -> &str {
    id.split('-').next().unwrap_or(id)
}

/// Parse a caller string like `"src/foo.rs:42"` or `"src/foo.rs:42 (transitive)"`
/// into `(uri, line)`. Returns `None` if the string can't be parsed.
fn parse_caller(caller: &str, repo_path: &Path) -> Option<(String, usize)> {
    // Strip optional trailing annotation like " (transitive)"
    let clean = if let Some(pos) = caller.find(" (") {
        &caller[..pos]
    } else {
        caller
    };
    let (path_part, line_part) = clean.rsplit_once(':')?;
    let line: usize = line_part.parse().ok()?;
    let path = Path::new(path_part);
    // If the path is already relative, use it as-is; otherwise strip the repo prefix.
    let rel = if path.is_absolute() {
        path.strip_prefix(repo_path).unwrap_or(path)
    } else {
        path
    };
    let uri = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/");
    Some((uri, line))
}

fn relative_uri(file: &Path, repo_path: &Path) -> String {
    let rel = file.strip_prefix(repo_path).unwrap_or(file);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

// ── Public builder (kept for tests) ──────────────────────────────────────────

pub fn build_sarif_log(
    findings: &[Finding],
    repo_path: &Path,
    blast_radius: Option<&BlastRadiusSummary>,
) -> SarifLog {
    // Collect unique rule prefixes in stable order
    let mut prefix_set: BTreeMap<String, &'static str> = BTreeMap::new();
    for f in findings {
        let prefix = extract_prefix(&f.id).to_string();
        prefix_set
            .entry(prefix.clone())
            .or_insert_with(|| rule_description(&prefix));
    }

    let rules: Vec<SarifReportingDescriptor> = prefix_set
        .iter()
        .map(|(prefix, desc)| SarifReportingDescriptor {
            id: prefix.clone(),
            short_description: SarifMessage {
                text: desc.to_string(),
            },
        })
        .collect();

    let prefix_index: BTreeMap<&str, usize> = prefix_set
        .keys()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();

    let results: Vec<SarifResult> = findings
        .iter()
        .filter(|f| !f.file.as_os_str().is_empty())
        .map(|f| {
            let prefix = extract_prefix(&f.id);
            let rule_index = prefix_index.get(prefix).copied().unwrap_or(0);

            let related_locations: Vec<SarifRelatedLocation> = f
                .callers
                .iter()
                .enumerate()
                .filter_map(|(i, caller)| {
                    let (uri, line) = parse_caller(caller, repo_path)?;
                    let label = if caller.contains("(transitive)") {
                        format!("transitive caller: {}", caller)
                    } else {
                        format!("caller: {}", caller)
                    };
                    Some(SarifRelatedLocation {
                        id: i + 1,
                        message: SarifMessage { text: label },
                        physical_location: SarifPhysicalLocation {
                            artifact_location: SarifArtifactLocation {
                                uri,
                                uri_base_id: "%SRCROOT%".to_string(),
                            },
                            region: SarifRegion {
                                start_line: line.max(1),
                            },
                        },
                    })
                })
                .collect();

            SarifResult {
                rule_id: prefix.to_string(),
                rule_index,
                level: severity_to_level(&f.severity).to_string(),
                message: SarifMessage {
                    text: f.message.clone(),
                },
                locations: vec![SarifLocation {
                    physical_location: SarifPhysicalLocation {
                        artifact_location: SarifArtifactLocation {
                            uri: relative_uri(&f.file, repo_path),
                            uri_base_id: "%SRCROOT%".to_string(),
                        },
                        region: SarifRegion {
                            start_line: f.line.max(1),
                        },
                    },
                }],
                related_locations,
            }
        })
        .collect();

    let properties = blast_radius.map(|br| SarifRunProperties {
        blast_radius: br.clone(),
    });

    SarifLog {
        schema: "https://raw.githubusercontent.com/oasis-tcs/sarif-spec/main/sarif-2.1/schema/sarif-schema-2.1.0.json".to_string(),
        version: "2.1.0".to_string(),
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: "Revet".to_string(),
                    semantic_version: revet_core::VERSION.to_string(),
                    information_uri: "https://github.com/umitkavala/revet".to_string(),
                    rules,
                },
            },
            results,
            properties,
        }],
    }
}

// ── Formatter struct ─────────────────────────────────────────────────────────

pub struct SarifFormatter {
    findings: Vec<Finding>,
    repo_path: PathBuf,
    blast_radius: Option<BlastRadiusSummary>,
}

impl SarifFormatter {
    pub fn new(repo_path: PathBuf) -> Self {
        Self {
            findings: Vec::new(),
            repo_path,
            blast_radius: None,
        }
    }
}

impl OutputFormatter for SarifFormatter {
    fn write_blast_radius(&mut self, summary: &BlastRadiusSummary) {
        self.blast_radius = Some(summary.clone());
    }

    fn write_finding(&mut self, finding: &Finding, _repo_path: &Path) {
        self.findings.push(finding.clone());
    }

    fn write_summary(
        &mut self,
        _summary: &ReviewSummary,
        _suppressed: &[SuppressedFinding],
        _elapsed: Duration,
        _run_id: Option<&str>,
    ) {
        // SARIF has no summary section — nothing to do.
    }

    fn write_no_files(&mut self, _elapsed: Duration) {
        // Empty findings list — finalize will emit a valid empty SARIF document.
    }

    fn finalize(&mut self) {
        let log = build_sarif_log(&self.findings, &self.repo_path, self.blast_radius.as_ref());
        match serde_json::to_string_pretty(&log) {
            Ok(json) => println!("{}", json),
            Err(e) => eprintln!("Failed to serialize SARIF: {}", e),
        }
    }
}
