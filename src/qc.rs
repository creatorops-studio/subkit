//! Subtitle QC: machine-readable timing/readability checks.
//!
//! Defaults follow the common broadcast/streaming practice (Netflix
//! timed-text style guide, EBU-TT): 20 CPS reading speed, 42 chars
//! per line, max 2 lines per cue, 0.83–7 s duration, ≥2 frames
//! (≈83 ms) between cues. Thresholds are configurable; the defaults
//! are the ones the report uses unless the caller overrides them.
//!
//! Severities: Error = the file is broken (overlap, invalid time,
//! empty cue, out-of-order); Warning = a viewer will struggle
//! (too fast, too long, too short, cramped gap); Info = cosmetic.

use crate::subs::{Subtitle, strip_markup};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "ERROR",
            Severity::Warning => "WARN ",
            Severity::Info => "INFO ",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    pub code: String,
    pub severity: Severity,
    /// 1-based cue index, when the issue belongs to one cue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue: Option<usize>,
    pub message: String,
    pub suggestion: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub errors: usize,
    pub warnings: usize,
    pub info: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct QcReport {
    pub format: String,
    pub cue_count: usize,
    pub total_duration_ms: i64,
    pub issues: Vec<Issue>,
    pub summary: Summary,
}

/// Tunable QC thresholds. `Default` is the broadcast-style set.
#[derive(Debug, Clone, Copy)]
pub struct QcConfig {
    /// CPS above this is a warning (default 20).
    pub max_cps: f64,
    /// CPS above this is an error (default 25).
    pub max_cps_error: f64,
    /// Duration below this (ms) is a warning (default 833).
    pub min_duration_ms: i64,
    /// Duration above this (ms) is a warning (default 7000).
    pub max_duration_ms: i64,
    /// Line longer than this many chars is a warning (default 42).
    pub max_line_chars: usize,
    /// Line longer than this many chars is an error (default 50).
    pub max_line_chars_error: usize,
    /// More lines than this per cue is a warning (default 2).
    pub max_lines: usize,
    /// Gap below this (ms) between cues is a warning (default 83).
    pub min_gap_ms: i64,
}

impl Default for QcConfig {
    fn default() -> Self {
        QcConfig {
            max_cps: 20.0,
            max_cps_error: 25.0,
            min_duration_ms: 833,
            max_duration_ms: 7000,
            max_line_chars: 42,
            max_line_chars_error: 50,
            max_lines: 2,
            min_gap_ms: 83,
        }
    }
}

fn issue(
    code: &str,
    severity: Severity,
    cue: Option<usize>,
    message: String,
    suggestion: String,
) -> Issue {
    Issue {
        code: code.to_string(),
        severity,
        cue,
        message,
        suggestion,
    }
}

/// Run every QC check on a parsed subtitle file.
pub fn check(sub: &Subtitle, cfg: &QcConfig) -> QcReport {
    let mut issues: Vec<Issue> = Vec::new();
    let mut prev_text: Option<String> = None;

    // Parse warnings are QC findings too (audit M3): the parser
    // flagged something suspicious (a duplicate SRT index, unbalanced
    // ASS braces, an unknown [Events] line) but kept going — until
    // now nothing ever surfaced them, so a suspicious file passed
    // QC clean. They are Info, not Warning: the file parsed.
    for w in &sub.warnings {
        issues.push(issue(
            "PARSE_WARNING",
            Severity::Info,
            None,
            w.clone(),
            "Review the source file — the parser flagged this but kept going.".into(),
        ));
    }

    for (pos, cue) in sub.cues.iter().enumerate() {
        let n = cue.index;
        // Ordering: start times must not go backwards.
        if pos > 0 && cue.start_ms < sub.cues[pos - 1].start_ms {
            issues.push(issue(
                "OUT_OF_ORDER",
                Severity::Error,
                Some(n),
                format!(
                    "cue {n} starts at {} ms, before the previous cue's start",
                    cue.start_ms
                ),
                "Sort cues by start time before publishing.".into(),
            ));
        }
        // Invalid time.
        if cue.end_ms <= cue.start_ms {
            issues.push(issue(
                "INVALID_TIME",
                Severity::Error,
                Some(n),
                format!(
                    "cue {n} ends at {} ms, not after its start at {} ms",
                    cue.end_ms, cue.start_ms
                ),
                "Set the end time after the start time, or drop the cue.".into(),
            ));
        }
        // Empty text.
        if cue.text.trim().is_empty() {
            issues.push(issue(
                "EMPTY_TEXT",
                Severity::Error,
                Some(n),
                format!("cue {n} has no visible text"),
                "Delete the cue or fill in its text.".into(),
            ));
        }
        // Overlap with the previous cue.
        if pos > 0 {
            let prev = &sub.cues[pos - 1];
            if cue.start_ms < prev.end_ms {
                issues.push(issue(
                    "OVERLAP",
                    Severity::Error,
                    Some(n),
                    format!(
                        "cue {n} starts at {} ms, {} ms before cue {} ends at {} ms",
                        cue.start_ms,
                        prev.end_ms - cue.start_ms,
                        prev.index,
                        prev.end_ms
                    ),
                    format!(
                        "Trim cue {} to end at {} ms, or shift cue {n} later.",
                        prev.index,
                        cue.start_ms - cfg.min_gap_ms
                    ),
                ));
            } else {
                let gap = cue.start_ms - prev.end_ms;
                if gap < cfg.min_gap_ms {
                    issues.push(issue(
                        "SMALL_GAP",
                        Severity::Warning,
                        Some(n),
                        format!(
                            "gap before cue {n} is only {gap} ms (minimum {} ms / 2 frames)",
                            cfg.min_gap_ms
                        ),
                        "Leave at least 2 frames between cues so the eye can register the change."
                            .into(),
                    ));
                }
            }
        }
        // Duration.
        let dur = cue.duration_ms();
        if dur > 0 {
            if dur < cfg.min_duration_ms {
                issues.push(issue(
                    "SHORT_DURATION",
                    Severity::Warning,
                    Some(n),
                    format!(
                        "cue {n} lasts only {dur} ms (minimum {} ms)",
                        cfg.min_duration_ms
                    ),
                    "Extend the end time, or merge the cue with a neighbour.".into(),
                ));
            }
            if dur > cfg.max_duration_ms {
                issues.push(issue(
                    "LONG_DURATION",
                    Severity::Warning,
                    Some(n),
                    format!(
                        "cue {n} lasts {dur} ms (maximum {} ms)",
                        cfg.max_duration_ms
                    ),
                    "Split the cue into two shorter cues.".into(),
                ));
            }
        }
        // Reading speed (CPS), measured on markup-stripped text.
        if let Some(cps) = cue.cps() {
            if cps > cfg.max_cps_error {
                issues.push(issue(
                    "CPS_TOO_HIGH",
                    Severity::Error,
                    Some(n),
                    format!(
                        "cue {n} reads at {cps:.1} characters/second (error above {:.0})",
                        cfg.max_cps_error
                    ),
                    "Split the cue or extend its duration; viewers cannot read this fast.".into(),
                ));
            } else if cps > cfg.max_cps {
                issues.push(issue(
                    "CPS_HIGH",
                    Severity::Warning,
                    Some(n),
                    format!(
                        "cue {n} reads at {cps:.1} characters/second (warning above {:.0})",
                        cfg.max_cps
                    ),
                    "Split the cue or extend its duration.".into(),
                ));
            }
        }
        // Line length and line count.
        let lines: Vec<&str> = cue.text.split('\n').collect();
        if lines.len() > cfg.max_lines {
            issues.push(issue(
                "TOO_MANY_LINES",
                Severity::Warning,
                Some(n),
                format!(
                    "cue {n} has {} lines (maximum {})",
                    lines.len(),
                    cfg.max_lines
                ),
                "Split the cue into two cues, one line group each.".into(),
            ));
        }
        for (li, line) in lines.iter().enumerate() {
            let len = strip_markup(line).chars().count();
            if len > cfg.max_line_chars_error {
                issues.push(issue(
                    "LINE_TOO_LONG",
                    Severity::Error,
                    Some(n),
                    format!(
                        "cue {n} line {} is {len} characters (error above {})",
                        li + 1,
                        cfg.max_line_chars_error
                    ),
                    "Break the line or split the cue.".into(),
                ));
            } else if len > cfg.max_line_chars {
                issues.push(issue(
                    "LINE_LONG",
                    Severity::Warning,
                    Some(n),
                    format!(
                        "cue {n} line {} is {len} characters (warning above {})",
                        li + 1,
                        cfg.max_line_chars
                    ),
                    "Break the line at a natural phrase boundary.".into(),
                ));
            }
        }
        // Leading/trailing whitespace.
        if cue.text != cue.text.trim() {
            issues.push(issue(
                "TRIM_WHITESPACE",
                Severity::Info,
                Some(n),
                format!("cue {n} has leading or trailing whitespace"),
                "Trim the cue text.".into(),
            ));
        }
        // Duplicate text in consecutive cues.
        if let Some(prev) = &prev_text {
            if *prev == cue.text {
                issues.push(issue(
                    "DUPLICATE_TEXT",
                    Severity::Warning,
                    Some(n),
                    format!(
                        "cue {n} repeats the exact text of cue {}",
                        sub.cues[pos - 1].index
                    ),
                    "Merge the two cues or change the wording.".into(),
                ));
            }
        }
        prev_text = Some(cue.text.clone());
    }

    let errors = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    let warnings = issues
        .iter()
        .filter(|i| i.severity == Severity::Warning)
        .count();
    let info = issues
        .iter()
        .filter(|i| i.severity == Severity::Info)
        .count();
    let total_duration_ms = sub.cues.iter().map(|c| c.end_ms).max().unwrap_or(0).max(0);
    QcReport {
        format: sub.format.name().to_string(),
        cue_count: sub.cues.len(),
        total_duration_ms,
        issues,
        summary: Summary {
            errors,
            warnings,
            info,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subs::{Format, parse};

    fn sub_of(srt: &str) -> Subtitle {
        parse(srt, Format::Srt).unwrap()
    }

    #[test]
    fn clean_file_has_no_issues() {
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:04,000\nHello world.\n\n2\n00:00:05,000 --> 00:00:08,000\nSecond cue here.\n",
        );
        let r = check(&sub, &QcConfig::default());
        assert_eq!(r.summary.errors, 0, "{:?}", r.issues);
        assert_eq!(r.summary.warnings, 0, "{:?}", r.issues);
    }

    #[test]
    fn overlap_is_an_error() {
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:05,000\nFirst.\n\n2\n00:00:04,000 --> 00:00:07,000\nSecond.\n",
        );
        let r = check(&sub, &QcConfig::default());
        assert!(
            r.issues
                .iter()
                .any(|i| i.code == "OVERLAP" && i.severity == Severity::Error)
        );
    }

    #[test]
    fn high_cps_is_flagged() {
        // 60 chars in 1 second = 60 CPS.
        let text = "x".repeat(60);
        let sub = sub_of(&format!("1\n00:00:01,000 --> 00:00:02,000\n{text}\n"));
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "CPS_TOO_HIGH"));
    }

    #[test]
    fn short_and_long_durations_flagged() {
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:01,400\nHi.\n\n2\n00:00:02,000 --> 00:00:12,000\nLong.\n",
        );
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "SHORT_DURATION"));
        assert!(r.issues.iter().any(|i| i.code == "LONG_DURATION"));
    }

    #[test]
    fn long_lines_flagged() {
        let line = "word ".repeat(12);
        let sub = sub_of(&format!("1\n00:00:01,000 --> 00:00:06,000\n{line}\n"));
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "LINE_TOO_LONG"));
    }

    #[test]
    fn invalid_time_and_empty_text_are_errors() {
        // The parser requires cue text, so build the invalid cue by
        // hand on top of a valid parse.
        let mut sub = sub_of(
            "1\n00:00:05,000 --> 00:00:07,000\nHi.\n\n2\n00:00:08,000 --> 00:00:10,000\nOk.\n",
        );
        sub.cues[0].end_ms = sub.cues[0].start_ms;
        sub.cues[0].text = String::new();
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "INVALID_TIME"));
        assert!(r.issues.iter().any(|i| i.code == "EMPTY_TEXT"));
    }

    #[test]
    fn parse_warnings_surface_as_info_issues() {
        // Regression (audit M3): duplicate SRT indices used to pass
        // QC clean because nothing ever read Subtitle.warnings.
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:02,000\nHi.\n\n1\n00:00:03,000 --> 00:00:04,000\nYo.\n",
        );
        assert!(!sub.warnings.is_empty());
        let r = check(&sub, &QcConfig::default());
        assert!(
            r.issues.iter().any(|i| i.code == "PARSE_WARNING"),
            "warnings: {:?}",
            sub.warnings
        );
        // A clean file has no parse warnings.
        let clean = sub_of("1\n00:00:01,000 --> 00:00:02,000\nHi.\n");
        let r2 = check(&clean, &QcConfig::default());
        assert!(!r2.issues.iter().any(|i| i.code == "PARSE_WARNING"));
    }

    #[test]
    fn duplicate_text_flagged() {
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:03,000\nSame.\n\n2\n00:00:04,000 --> 00:00:06,000\nSame.\n",
        );
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "DUPLICATE_TEXT"));
    }

    #[test]
    fn small_gap_flagged() {
        let sub = sub_of(
            "1\n00:00:01,000 --> 00:00:03,000\nFirst.\n\n2\n00:00:03,020 --> 00:00:05,000\nSecond.\n",
        );
        let r = check(&sub, &QcConfig::default());
        assert!(r.issues.iter().any(|i| i.code == "SMALL_GAP"));
    }
}
