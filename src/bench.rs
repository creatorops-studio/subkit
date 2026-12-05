//! Benchmark: parse/QC/convert timings, peak RSS, binary size, and
//! the token saving of a fix-spec JSON vs the agent hand-rewriting
//! the whole subtitle file for the same job.
//!
//! Token method (same as the sibling tools): tokens ≈ characters / 4.
//! The hand-rewritten file is kept VERBATIM in this file so the
//! comparison is reproducible — it is the corrected subtitle file an
//! agent without subkit would have to produce by reading the whole
//! broken file and writing the whole fixed file.

use crate::qc::{QcConfig, check};
use crate::retime::{FixOptions, apply_fix};
use crate::subs::{Format, parse, serialize};
use serde::Serialize;
use std::time::Instant;

/// The fix-spec JSON for the sample job (the whole agent input).
/// An agent with subkit writes this (~30 tokens) and runs
/// `subkit fix fix.json`.
pub const SPEC_FIX_JSON: &str = r#"{"input": "sample.srt", "output": "fixed.srt", "fix": {"trim_overlaps": true, "min_gap_ms": 83, "extend_short_ms": 833}}"#;

/// The corrected subtitle file an agent WITHOUT subkit would have to
/// produce by hand: read the whole broken sample, fix the timings,
/// and write the whole file back out. Kept verbatim (24 cues).
pub const HAND_FIXED_SRT: &str = include_str!("../examples/sample-fixed.srt");

/// Tokens ≈ characters / 4 (the approximation every sibling uses).
pub fn count_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

#[derive(Debug, Clone, Serialize)]
pub struct Timing {
    pub job: String,
    /// Three runs, milliseconds.
    pub runs_ms: Vec<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Benchmark {
    pub timings: Vec<Timing>,
    pub peak_rss_kb: u64,
    pub binary_size_bytes: u64,
    pub spec_tokens: usize,
    pub hand_fixed_tokens: usize,
    pub token_saving: f64,
}

fn peak_rss_kb() -> u64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(v) = line.strip_prefix("VmHWM:") {
                    if let Some(n) = v.trim().split_whitespace().next() {
                        return n.parse().unwrap_or(0);
                    }
                }
            }
        }
        0
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

fn time_it<F: FnMut()>(mut f: F) -> Vec<f64> {
    let mut runs = Vec::new();
    for _ in 0..3 {
        let t0 = Instant::now();
        f();
        runs.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    runs
}

/// Run the benchmark on the sample files in `examples/`.
pub fn run(examples_dir: &std::path::Path) -> Result<Benchmark, String> {
    let sample_path = examples_dir.join("sample.srt");
    let sample_text = std::fs::read_to_string(&sample_path)
        .map_err(|e| format!("cannot read {}: {e}", sample_path.display()))?;
    let mut timings = Vec::new();

    timings.push(Timing {
        job: "parse sample.srt (24 cues)".into(),
        runs_ms: time_it(|| {
            let _ = parse(&sample_text, Format::Srt).unwrap();
        }),
    });
    timings.push(Timing {
        job: "parse + QC sample.srt".into(),
        runs_ms: time_it(|| {
            let sub = parse(&sample_text, Format::Srt).unwrap();
            let _ = check(&sub, &QcConfig::default());
        }),
    });
    timings.push(Timing {
        job: "parse + fix sample.srt".into(),
        runs_ms: time_it(|| {
            let mut sub = parse(&sample_text, Format::Srt).unwrap();
            let _ = apply_fix(&mut sub, &FixOptions::default());
        }),
    });
    timings.push(Timing {
        job: "parse + convert SRT -> VTT".into(),
        runs_ms: time_it(|| {
            let sub = parse(&sample_text, Format::Srt).unwrap();
            let _ = serialize(&sub, Format::Vtt);
        }),
    });
    timings.push(Timing {
        job: "parse + convert SRT -> ASS".into(),
        runs_ms: time_it(|| {
            let sub = parse(&sample_text, Format::Srt).unwrap();
            let _ = serialize(&sub, Format::Ass);
        }),
    });

    let binary_path =
        std::env::current_exe().map_err(|e| format!("cannot find own binary: {e}"))?;
    let binary_size_bytes = std::fs::metadata(&binary_path)
        .map(|m| m.len())
        .unwrap_or(0);
    let spec_tokens = count_tokens(SPEC_FIX_JSON);
    let hand_tokens = count_tokens(HAND_FIXED_SRT);
    let token_saving = hand_tokens as f64 / spec_tokens as f64;
    Ok(Benchmark {
        timings,
        peak_rss_kb: peak_rss_kb(),
        binary_size_bytes,
        spec_tokens,
        hand_fixed_tokens: hand_tokens,
        token_saving,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_counting_matches_sibling_method() {
        assert_eq!(count_tokens("abcd"), 1);
        assert_eq!(count_tokens("abcde"), 2);
        assert_eq!(count_tokens(""), 0);
    }

    #[test]
    fn benchmark_runs_on_examples() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples");
        let b = run(&dir).unwrap();
        assert_eq!(b.timings.len(), 5);
        assert!(b.token_saving > 1.0, "saving {}", b.token_saving);
        assert!(b.spec_tokens < b.hand_fixed_tokens);
    }
}
