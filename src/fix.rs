//! Run a fix-spec JSON file end to end: load the input, apply
//! shift/scale/fix, write the output, report what changed.
//!
//! The spec itself is a small JSON document (see `examples/fix.json`).
//! It is untrusted data: paths are validated, the input is read
//! through the capped regular-file reader, and the output is never
//! the input file.

use crate::qc::{QcConfig, check};
use crate::retime::{FixReport, FixSpec, apply_fix, format_name, scale, shift};
use crate::subs::{Format, MAX_FILE_BYTES, parse, serialize};
use crate::util::{open_output_file, read_capped_text, same_file};
use std::io::Write as _;
use std::path::PathBuf;

/// Load a fix-spec JSON file (capped at 1 MiB — a spec is small).
pub fn load_spec(path: &PathBuf) -> Result<FixSpec, String> {
    let text = read_capped_text(path, 1024 * 1024)?;
    serde_json::from_str(&text).map_err(|e| format!("invalid fix spec {}: {e}", path.display()))
}

/// Run a fix spec and write the output. Returns the report.
pub fn run_spec(spec: &FixSpec) -> Result<FixReport, String> {
    let in_path = PathBuf::from(&spec.input);
    let out_path = PathBuf::from(&spec.output);
    if same_file(&in_path, &out_path) {
        return Err("output path must differ from input path".to_string());
    }
    let in_format = Format::from_path(&in_path).ok_or_else(|| {
        format!(
            "cannot guess the format from {} (want .srt, .vtt, .ass or .ssa)",
            crate::util::escape_unsafe_text(&spec.input)
        )
    })?;
    let out_format = match &spec.format {
        None => in_format,
        Some(f) => match f.to_ascii_lowercase().as_str() {
            "srt" => Format::Srt,
            "vtt" => Format::Vtt,
            "ass" | "ssa" => Format::Ass,
            other => {
                return Err(format!(
                    "unknown output format {} (want srt, vtt or ass)",
                    crate::util::snippet(other)
                ));
            }
        },
    };
    let text = read_capped_text(&in_path, MAX_FILE_BYTES)?;
    let mut sub = parse(&text, in_format)?;

    let before = check(&sub, &QcConfig::default());
    if let Some(ms) = spec.shift_ms {
        shift(&mut sub, ms)?;
    }
    if let Some(f) = spec.scale {
        scale(&mut sub, f, spec.anchor_ms.unwrap_or(0))?;
    }
    // Reject nonsensical repair parameters (negative min_gap /
    // extend_short) before anything is applied — a negative min_gap
    // would EXTEND overlaps instead of trimming them (audit M1).
    spec.fix.validate()?;
    let (applied, skipped) = apply_fix(&mut sub, &spec.fix)?;
    let after = check(&sub, &QcConfig::default());

    let out_text = serialize(&sub, out_format);
    let mut file = open_output_file(&out_path)?;
    file.write_all(out_text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", spec.output))?;

    Ok(FixReport {
        input: spec.input.clone(),
        output: spec.output.clone(),
        format: format_name(out_format).to_string(),
        cue_count: sub.cues.len(),
        applied,
        skipped,
        errors_before: before.summary.errors,
        errors_after: after.summary.errors,
        warnings_before: before.summary.warnings,
        warnings_after: after.summary.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_srt(dir: &std::path::Path, name: &str, content: &str) -> PathBuf {
        let _ = std::fs::create_dir_all(dir);
        let p = dir.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn run_spec_fixes_overlap_and_reports() {
        let dir = std::env::temp_dir().join("subkit-fix-spec");
        let input = write_srt(
            &dir,
            "in.srt",
            "1\n00:00:01,000 --> 00:00:05,000\nFirst.\n\n2\n00:00:04,000 --> 00:00:07,000\nSecond.\n",
        );
        let spec = FixSpec {
            input: input.to_string_lossy().to_string(),
            output: dir.join("out.srt").to_string_lossy().to_string(),
            format: None,
            shift_ms: None,
            scale: None,
            anchor_ms: None,
            fix: Default::default(),
        };
        let report = run_spec(&spec).unwrap();
        assert_eq!(report.errors_before, 1);
        assert_eq!(report.errors_after, 0);
        assert!(!report.applied.is_empty());
        let out = std::fs::read_to_string(dir.join("out.srt")).unwrap();
        assert!(out.contains("00:00:03,917"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_spec_refuses_output_over_input() {
        let dir = std::env::temp_dir().join("subkit-fix-same");
        let input = write_srt(&dir, "in.srt", "1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        let spec = FixSpec {
            input: input.to_string_lossy().to_string(),
            output: input.to_string_lossy().to_string(),
            format: None,
            shift_ms: None,
            scale: None,
            anchor_ms: None,
            fix: Default::default(),
        };
        let err = run_spec(&spec).expect_err("output == input must be refused");
        assert!(err.contains("must differ"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_spec_rejects_invalid_json() {
        let dir = std::env::temp_dir().join("subkit-fix-badjson");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("bad.json");
        std::fs::write(&p, "{not json").unwrap();
        assert!(load_spec(&p).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
