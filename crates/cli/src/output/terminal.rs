//! Terminal output formatter — rich coloured block layout.
//!
//! Each finding renders as a two-part block:
//!
//! ```text
//!   ✗  BREAKING   src/foo.rs:42
//!   |  Function signature changed — 3 dependent(s) affected
//!   |  Fix: update all call sites
//! ```

use colored::Colorize;
use revet_core::{
    BlastRadiusSummary, Finding, ReviewSummary, RiskLevel, Severity, SuppressedFinding,
};
use std::path::Path;
use std::time::Duration;

use super::OutputFormatter;

// ── Formatter struct ─────────────────────────────────────────────────────────

pub struct TerminalFormatter {
    show_suppressed: bool,
    printed: usize, // total blocks printed so far (for blank-line spacing)
}

impl TerminalFormatter {
    pub fn new(show_suppressed: bool) -> Self {
        Self {
            show_suppressed,
            printed: 0,
        }
    }
}

impl Default for TerminalFormatter {
    fn default() -> Self {
        Self::new(false)
    }
}

// ── OutputFormatter impl ─────────────────────────────────────────────────────

impl OutputFormatter for TerminalFormatter {
    fn write_blast_radius(&mut self, summary: &BlastRadiusSummary) {
        if summary.directly_modified == 0 {
            return;
        }

        // Box layout (all measurements in visible characters, ignoring ANSI codes):
        //   2-space indent + ┌ + 44 inner chars + ┐ = 48 chars total per line
        //   Content rows:    2-space indent + │ + space + 43 content chars + │
        let inner = 44usize; // chars between box corners
        let content_width = inner - 1; // 43: room after leading space, before closing │

        let title = "\u{2500} Blast Radius "; // "─ Blast Radius " is 15 chars
        let fill = "\u{2500}".repeat(inner - title.len());
        println!();
        println!("  \u{250c}{}{}\u{2510}", title, fill); // ┌─ Blast Radius ──...──┐

        // Risk row — value is colored, so manually compute padding to avoid ANSI
        // escape codes inflating the apparent width.
        let (risk_display, risk_visible_len) = match summary.risk {
            RiskLevel::Low => ("LOW".green().bold().to_string(), 3usize),
            RiskLevel::Medium => ("MEDIUM".yellow().bold().to_string(), 6usize),
            RiskLevel::High => ("HIGH".red().bold().to_string(), 4usize),
        };
        let risk_label = "Risk: ";
        let risk_padding = " ".repeat(content_width - risk_label.len() - risk_visible_len);
        println!(
            "  \u{2502} {}{}{}\u{2502}",
            risk_label, risk_display, risk_padding
        ); // │ Risk: MEDIUM...│

        // Data rows — plain strings, safe to use format width.
        let rows: &[(&str, String)] = &[
            (
                "Modified symbols:",
                summary.directly_modified.to_string(),
            ),
            (
                "Affected call sites:",
                summary.transitively_affected.to_string(),
            ),
            ("Affected files:", summary.affected_files.to_string()),
            (
                "Crosses module boundary:",
                if summary.crosses_module_boundary {
                    "yes".to_string()
                } else {
                    "no".to_string()
                },
            ),
        ];
        for (label, val) in rows {
            let content = format!("{:<26}{}", label, val);
            // Pad `content` to exactly content_width chars before the closing │.
            println!("  \u{2502} {:width$}\u{2502}", content, width = content_width);
        }

        println!("  \u{2514}{}\u{2518}", "\u{2500}".repeat(inner)); // └────────────────┘
        println!();
    }

    fn write_finding(&mut self, finding: &Finding, repo_path: &Path) {
        if self.printed > 0 {
            println!();
        }
        self.printed += 1;
        println!("{}", finding_block(finding, repo_path));
    }

    fn write_suppressed(&mut self, sf: &SuppressedFinding, repo_path: &Path) {
        if !self.show_suppressed {
            return;
        }
        if self.printed > 0 {
            println!();
        }
        self.printed += 1;
        println!("{}", suppressed_block(sf, repo_path));
    }

    fn write_summary(
        &mut self,
        summary: &ReviewSummary,
        suppressed: &[SuppressedFinding],
        elapsed: Duration,
        run_id: Option<&str>,
    ) {
        if self.printed > 0 {
            println!();
        }

        println!("  {}", "\u{2500}".repeat(60).dimmed());

        // Error / warning / info counts
        let errors_str = if summary.errors > 0 {
            format!(
                "{} {}",
                summary.errors,
                if summary.errors == 1 {
                    "error"
                } else {
                    "errors"
                }
            )
            .red()
            .to_string()
        } else {
            "0 errors".dimmed().to_string()
        };

        let warnings_str = if summary.warnings > 0 {
            format!(
                "{} {}",
                summary.warnings,
                if summary.warnings == 1 {
                    "warning"
                } else {
                    "warnings"
                }
            )
            .yellow()
            .to_string()
        } else {
            "0 warnings".dimmed().to_string()
        };

        let info_str = format!("{} info", summary.info).dimmed().to_string();

        println!(
            "  {} \u{00b7} {} \u{00b7} {}",
            errors_str, warnings_str, info_str
        );

        // Technical debt estimate
        let debt = summary.total_debt_minutes();
        if debt > 0 {
            let debt_str = format_debt(debt);
            println!("  {}", format!("Technical debt: {}", debt_str).dimmed());
        }

        // Suppression breakdown
        if !suppressed.is_empty() {
            let baseline = suppressed.iter().filter(|s| s.reason == "baseline").count();
            let inline = suppressed.iter().filter(|s| s.reason == "inline").count();
            let per_path = suppressed
                .iter()
                .filter(|s| s.reason.starts_with("per-path"))
                .count();

            let mut parts = Vec::new();
            if baseline > 0 {
                parts.push(format!("{} baselined", baseline));
            }
            if inline > 0 {
                parts.push(format!("{} inline", inline));
            }
            if per_path > 0 {
                parts.push(format!("{} per-path", per_path));
            }

            println!(
                "  {}",
                format!(
                    "{} finding(s) suppressed ({})",
                    suppressed.len(),
                    parts.join(", ")
                )
                .dimmed()
            );
        }

        // Files analyzed with optional language breakdown
        let lang_detail = if summary.files_by_language.is_empty() {
            String::new()
        } else {
            let mut langs: Vec<(&String, &usize)> = summary.files_by_language.iter().collect();
            langs.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let parts: Vec<String> = langs
                .iter()
                .map(|(lang, count)| format!("{}: {}", lang, count))
                .collect();
            format!(" ({})", parts.join(", "))
        };
        println!(
            "  {}",
            format!(
                "{} files analyzed{} \u{00b7} {} nodes parsed",
                summary.files_analyzed, lang_detail, summary.nodes_parsed
            )
            .dimmed()
        );

        println!(
            "  {}",
            format!("Time: {:.1}s", elapsed.as_secs_f64()).green()
        );

        if let Some(id) = run_id {
            println!("  {}", format!("Run log: revet log --show {}", id).dimmed());
        }
    }

    fn write_no_files(&mut self, elapsed: Duration) {
        println!("  {}", "No supported files found.".dimmed());
        println!(
            "  {}",
            format!("Time: {:.1}s", elapsed.as_secs_f64()).green()
        );
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn format_debt(minutes: usize) -> String {
    if minutes < 60 {
        format!("{}m", minutes)
    } else {
        let h = minutes / 60;
        let m = minutes % 60;
        if m == 0 {
            format!("{}h", h)
        } else {
            format!("{}h {}m", h, m)
        }
    }
}

// ── Rendering helpers ────────────────────────────────────────────────────────

fn finding_block(f: &Finding, repo_path: &Path) -> String {
    let label = f.id.split('-').next().unwrap_or(&f.id);

    let (icon, colored_label) = match f.severity {
        Severity::Error => ("✗".red().bold().to_string(), label.red().bold().to_string()),
        Severity::Warning => (
            "⚠".yellow().bold().to_string(),
            label.yellow().bold().to_string(),
        ),
        Severity::Info => ("·".blue().to_string(), label.blue().to_string()),
    };

    let display = f.file.strip_prefix(repo_path).unwrap_or(&f.file);
    let file_line = if f.line > 0 {
        format!("{}:{}", display.display(), f.line)
            .cyan()
            .to_string()
    } else {
        display.display().to_string().cyan().to_string()
    };

    let pipe = "|".dimmed();
    let mut lines = vec![format!("  {}  {}   {}", icon, colored_label, file_line)];

    for msg_line in f.message.lines() {
        // Lines starting with "→" are caller/path references — highlight in cyan
        let trimmed = msg_line.trim_start();
        if trimmed.starts_with('\u{2192}') {
            lines.push(format!("  {}  {}", pipe, trimmed.cyan()));
        } else {
            lines.push(format!("  {}  {}", pipe, msg_line.dimmed()));
        }
    }

    // Render caller locations with header and 10-item cap
    if !f.callers.is_empty() {
        let total = f.callers.len();
        let cap = total.min(10);
        lines.push(format!(
            "  {}  {}",
            pipe,
            format!("\u{21b3} callers ({}):", total).dimmed()
        ));
        for caller in f.callers.iter().take(cap) {
            lines.push(format!("  {}    {}", pipe, caller.cyan()));
        }
        if total > 10 {
            lines.push(format!(
                "  {}    {}",
                pipe,
                format!("... and {} more", total - 10).dimmed()
            ));
        }
    }

    if let Some(s) = &f.suggestion {
        lines.push(format!("  {}  {}", pipe, format!("Fix: {}", s).dimmed()));
    }

    if let Some(note) = &f.ai_note {
        let prefix = if f.ai_false_positive {
            "🤖 [likely false positive] "
        } else {
            "🤖 "
        };
        lines.push(format!(
            "  {}  {}",
            pipe,
            format!("{}{}", prefix, note).dimmed()
        ));
    }

    lines.join("\n")
}

fn suppressed_block(sf: &SuppressedFinding, repo_path: &Path) -> String {
    let f = &sf.finding;
    let label = f.id.split('-').next().unwrap_or(&f.id);

    let icon = match f.severity {
        Severity::Error => "✗",
        Severity::Warning => "⚠",
        Severity::Info => "·",
    };

    let display = f.file.strip_prefix(repo_path).unwrap_or(&f.file);
    let file_line = if f.line > 0 {
        format!("{}:{}", display.display(), f.line)
    } else {
        display.display().to_string()
    };

    let header = format!("  {}  {}   {}", icon, label, file_line).dimmed();
    let pipe = "|".dimmed();

    format!(
        "{}\n  {}  {}\n  {}  {}",
        header,
        pipe,
        f.message.as_str().dimmed(),
        pipe,
        format!("[suppressed: {}]", sf.reason).dimmed()
    )
}
