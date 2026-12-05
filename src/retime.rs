//! Retime and fix subtitle files.
//!
//! `shift` moves every cue by a fixed offset; `scale` stretches or
//! compresses timing around an anchor (default 0). Both refuse to
//! produce a cue that starts before 0 — a shift that would do that
//! is an error naming the first offending cue, never a silent clamp.
//!
//! `fix` applies the safe automatic repairs from a JSON spec:
//! trim overlaps, enforce a minimum gap by shifting later cues,
//! extend cues that are too short (only when it creates no overlap).
//! Every repair is reported; nothing is applied silently. Line
//! length, CPS and text are never auto-edited — those need a human
//! (or the agent) to reword, and the QC report says so.

use crate::subs::{Format, Subtitle};
use serde::{Deserialize, Serialize};

/// What every timing transform and writer refuses: a cue that would
/// start before 0, or end at or before its own start. Used by
/// `shift`/`scale` (so a transform never silently propagates a broken
/// file) and by the CLI/MCP write paths for `convert`/`retime`.
pub fn validate_times(sub: &Subtitle) -> Result<(), String> {
    for cue in &sub.cues {
        if cue.start_ms < 0 {
            return Err(format!(
                "cue {} would start at {} ms (before 0) — refusing; use a smaller shift or a later anchor",
                cue.index, cue.start_ms
            ));
        }
        if cue.end_ms < 0 {
            return Err(format!(
                "cue {} would end at {} ms (before 0) — refusing",
                cue.index, cue.end_ms
            ));
        }
        if cue.end_ms <= cue.start_ms {
            return Err(format!(
                "cue {} ends at {} ms, not after its start at {} ms — refusing to write a broken cue; run `check` and `fix` first",
                cue.index, cue.end_ms, cue.start_ms
            ));
        }
    }
    Ok(())
}

/// Shift every cue by `offset_ms` (may be negative).
pub fn shift(sub: &mut Subtitle, offset_ms: i64) -> Result<(), String> {
    // Checked addition: start + i64::MAX wraps in release builds and
    // would produce a bogus negative time (caught later, but the
    // error message would lie about the value). Refuse cleanly.
    for cue in &mut sub.cues {
        cue.start_ms = cue.start_ms.checked_add(offset_ms).ok_or_else(|| {
            format!(
                "cue {}: shift of {offset_ms} ms overflows the time range",
                cue.index
            )
        })?;
        cue.end_ms = cue.end_ms.checked_add(offset_ms).ok_or_else(|| {
            format!(
                "cue {}: shift of {offset_ms} ms overflows the time range",
                cue.index
            )
        })?;
    }
    validate_times(sub)
}

/// Scale timing around `anchor_ms`: new = anchor + (old - anchor) * factor.
/// Factor must be finite and > 0.
pub fn scale(sub: &mut Subtitle, factor: f64, anchor_ms: i64) -> Result<(), String> {
    if !factor.is_finite() || factor <= 0.0 {
        return Err(format!(
            "scale factor must be a finite number > 0, got {factor}"
        ));
    }
    // f64 arithmetic: exact for all realistic ms values (< 2^53) and
    // saturating — never wrapping — for absurd anchors (i64 subtraction
    // would overflow for anchor = i64::MIN). But saturation is NOT a
    // valid result: a factor that pushes a time past i64::MAX (or a
    // tiny factor that rounds every cue to 00:00:00,000) collapses
    // distinct cues into one zero-duration timestamp (audit H2).
    // Refuse before casting, and validate the result afterwards.
    let a = anchor_ms as f64;
    for cue in &mut sub.cues {
        let start = a + (cue.start_ms as f64 - a) * factor;
        let end = a + (cue.end_ms as f64 - a) * factor;
        for (which, v) in [("start", start), ("end", end)] {
            if !v.is_finite() || v >= i64::MAX as f64 || v < i64::MIN as f64 {
                return Err(format!(
                    "cue {}: scale x{factor} pushes the {which} time out of range — refusing",
                    cue.index
                ));
            }
        }
        cue.start_ms = start.round() as i64;
        cue.end_ms = end.round() as i64;
    }
    validate_times(sub)
}

/// Options for the automatic `fix` pass, as written in a fix-spec JSON.
#[derive(Debug, Clone, Deserialize)]
pub struct FixOptions {
    /// Trim each cue's end to (next start - min_gap_ms) when it overlaps.
    #[serde(default = "default_true")]
    pub trim_overlaps: bool,
    /// Minimum gap (ms) enforced between cues by shifting later cues.
    /// 0 disables. Default 83.
    #[serde(default)]
    pub min_gap_ms: Option<i64>,
    /// Extend cues shorter than this many ms (0 disables). Default 0.
    #[serde(default)]
    pub extend_short_ms: Option<i64>,
}

impl Default for FixOptions {
    // NOTE: do NOT derive Default — the derived one sets
    // trim_overlaps to false, which silently disables the main repair.
    fn default() -> Self {
        FixOptions {
            trim_overlaps: true,
            min_gap_ms: None,
            extend_short_ms: None,
        }
    }
}

fn default_true() -> bool {
    true
}

impl FixOptions {
    pub fn min_gap(&self) -> i64 {
        self.min_gap_ms.unwrap_or(83)
    }
    pub fn extend_short(&self) -> i64 {
        self.extend_short_ms.unwrap_or(0)
    }

    /// Reject nonsensical repair parameters before anything is
    /// applied. A negative `min_gap_ms` does not "fix" anything: Pass
    /// 1 would EXTEND overlaps instead of trimming them (audit M1),
    /// and a negative `extend_short_ms` is meaningless.
    pub fn validate(&self) -> Result<(), String> {
        if self.min_gap() < 0 {
            return Err(format!("min_gap_ms must be >= 0, got {}", self.min_gap()));
        }
        if self.extend_short() < 0 {
            return Err(format!(
                "extend_short_ms must be >= 0, got {}",
                self.extend_short()
            ));
        }
        Ok(())
    }
}

/// A fix-spec JSON file: what to fix, in one small document.
#[derive(Debug, Clone, Deserialize)]
pub struct FixSpec {
    pub input: String,
    pub output: String,
    /// Output format: "srt" | "vtt" | "ass". Defaults to the input format.
    #[serde(default)]
    pub format: Option<String>,
    /// Shift every cue by this many ms (applied first).
    #[serde(default)]
    pub shift_ms: Option<i64>,
    /// Scale timing by this factor around `anchor_ms` (applied second).
    #[serde(default)]
    pub scale: Option<f64>,
    /// Anchor for `scale` (default 0).
    #[serde(default)]
    pub anchor_ms: Option<i64>,
    /// Automatic repairs (applied last).
    #[serde(default)]
    pub fix: FixOptions,
}

#[derive(Debug, Clone, Serialize)]
pub struct FixReport {
    pub input: String,
    pub output: String,
    pub format: String,
    pub cue_count: usize,
    /// One line per repair that was actually applied.
    pub applied: Vec<String>,
    /// Repairs that were requested but could not be applied safely.
    pub skipped: Vec<String>,
    pub errors_before: usize,
    pub errors_after: usize,
    pub warnings_before: usize,
    pub warnings_after: usize,
}

/// Apply the automatic repairs in `opts` to `sub`, in file order.
/// Returns (applied, skipped) descriptions. Returns Err — and applies
/// nothing further — when the requested repair overflows i64 (audit
/// H1): a `min_gap_ms` or `extend_short_ms` near i64::MAX used to wrap
/// and write corrupt subtitles with exit 0. Callers validate the
/// options (non-negative) first via [`FixOptions::validate`].
pub fn apply_fix(
    sub: &mut Subtitle,
    opts: &FixOptions,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut applied: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let min_gap = opts.min_gap();
    let extend_short = opts.extend_short();

    // Pass 1: trim overlaps (end -> next start - min_gap), only when
    // the trimmed cue keeps a positive duration.
    if opts.trim_overlaps {
        for i in 0..sub.cues.len().saturating_sub(1) {
            let next_start = sub.cues[i + 1].start_ms;
            if sub.cues[i].end_ms > next_start {
                let new_end = next_start.checked_sub(min_gap).ok_or_else(|| {
                    format!(
                        "cue {}: trim overflows the time range (next start {next_start} ms, min_gap {min_gap} ms)",
                        sub.cues[i].index
                    )
                })?;
                if new_end > sub.cues[i].start_ms {
                    let old_end = sub.cues[i].end_ms;
                    sub.cues[i].end_ms = new_end;
                    applied.push(format!(
                        "cue {}: trimmed end {} -> {} ms (overlap with cue {})",
                        sub.cues[i].index,
                        old_end,
                        new_end,
                        sub.cues[i + 1].index
                    ));
                } else {
                    skipped.push(format!(
                        "cue {}: cannot trim overlap with cue {} (would leave {} ms or less)",
                        sub.cues[i].index,
                        sub.cues[i + 1].index,
                        new_end.saturating_sub(sub.cues[i].start_ms)
                    ));
                }
            }
        }
    }

    // Pass 2: enforce the minimum gap by shifting later cues forward.
    // Walk forward carrying a shift that only grows.
    if min_gap > 0 {
        let mut shift: i64 = 0;
        for i in 0..sub.cues.len() {
            if shift != 0 {
                sub.cues[i].start_ms =
                    sub.cues[i].start_ms.checked_add(shift).ok_or_else(|| {
                        format!(
                            "cue {}: gap shift overflows the time range",
                            sub.cues[i].index
                        )
                    })?;
                sub.cues[i].end_ms = sub.cues[i].end_ms.checked_add(shift).ok_or_else(|| {
                    format!(
                        "cue {}: gap shift overflows the time range",
                        sub.cues[i].index
                    )
                })?;
            }
            if i + 1 < sub.cues.len() {
                let gap = sub.cues[i + 1].start_ms - sub.cues[i].end_ms;
                if gap < min_gap {
                    let need = min_gap.checked_sub(gap).ok_or_else(|| {
                        format!(
                            "cue {}: minimum gap {min_gap} ms overflows the time range",
                            sub.cues[i + 1].index
                        )
                    })?;
                    shift = shift.checked_add(need).ok_or_else(|| {
                        format!(
                            "cue {}: accumulated gap shift overflows the time range",
                            sub.cues[i + 1].index
                        )
                    })?;
                    applied.push(format!(
                        "cue {}: shifted {} ms later (gap was {gap} ms, minimum {min_gap} ms)",
                        sub.cues[i + 1].index,
                        need
                    ));
                }
            }
        }
    }

    // Pass 3: extend cues that are too short, only when the extension
    // does not create an overlap with the next cue. Zero-duration
    // cues (dur == 0) are extended too — that is the one repair that
    // can fix an INVALID_TIME error (audit M5); inverted cues
    // (dur < 0) are skipped, because which end is wrong is unknowable.
    if extend_short > 0 {
        for i in 0..sub.cues.len() {
            let dur = sub.cues[i].duration_ms();
            if dur < 0 {
                skipped.push(format!(
                    "cue {}: ends before it starts ({} ms) — fix the timing manually",
                    sub.cues[i].index, dur
                ));
                continue;
            }
            if dur < extend_short {
                let new_end = sub.cues[i]
                    .start_ms
                    .checked_add(extend_short)
                    .ok_or_else(|| {
                        format!(
                            "cue {}: extension overflows the time range",
                            sub.cues[i].index
                        )
                    })?;
                let next_start = sub.cues.get(i + 1).map(|c| c.start_ms);
                // new_end + min_gap overflowing means the sum is
                // astronomically large — definitely past the next cue.
                let overlaps = match next_start {
                    Some(ns) => new_end.checked_add(min_gap).map(|s| s > ns).unwrap_or(true),
                    None => false,
                };
                if overlaps {
                    let ns = next_start.unwrap();
                    skipped.push(format!(
                        "cue {}: cannot extend to {extend_short} ms (next cue starts at {ns} ms)",
                        sub.cues[i].index
                    ));
                } else {
                    sub.cues[i].end_ms = new_end;
                    applied.push(format!(
                        "cue {}: extended end to {new_end} ms (was {dur} ms)",
                        sub.cues[i].index
                    ));
                }
            }
        }
    }

    Ok((applied, skipped))
}

/// Format name for a fix report (`"srt"` / `"vtt"` / `"ass"`).
pub fn format_name(f: Format) -> &'static str {
    f.name()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subs::{Format, parse};

    fn sub_of(srt: &str) -> Subtitle {
        parse(srt, Format::Srt).unwrap()
    }

    #[test]
    fn shift_moves_all_cues() {
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        shift(&mut sub, 1500).unwrap();
        assert_eq!(sub.cues[0].start_ms, 2500);
        assert_eq!(sub.cues[0].end_ms, 5500);
    }

    #[test]
    fn shift_refuses_negative_start() {
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        let err = shift(&mut sub, -1500).expect_err("negative start must be refused");
        assert!(err.contains("before 0"), "{err}");
    }

    #[test]
    fn shift_refuses_overflow() {
        // Regression (manual review): start + i64::MAX wrapped in
        // release builds to a bogus negative time. Refuse cleanly.
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        let err = shift(&mut sub, i64::MAX).expect_err("overflowing shift must be refused");
        assert!(err.contains("overflows"), "{err}");
    }

    #[test]
    fn scale_stretches_around_anchor() {
        let mut sub = sub_of(
            "1\n00:00:10,000 --> 00:00:12,000\nHi.\n\n2\n00:00:20,000 --> 00:00:22,000\nYo.\n",
        );
        scale(&mut sub, 2.0, 0).unwrap();
        assert_eq!(sub.cues[0].start_ms, 20_000);
        assert_eq!(sub.cues[1].start_ms, 40_000);
        assert_eq!(sub.cues[1].end_ms, 44_000);
    }

    #[test]
    fn scale_rejects_bad_factors() {
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        assert!(scale(&mut sub, 0.0, 0).is_err());
        assert!(scale(&mut sub, -1.0, 0).is_err());
        assert!(scale(&mut sub, f64::NAN, 0).is_err());
        assert!(scale(&mut sub, f64::INFINITY, 0).is_err());
    }

    #[test]
    fn scale_with_extreme_anchor_is_refused_not_wrapped() {
        // Regression (manual review + audit H2): cue - anchor
        // overflowed i64 for anchor = i64::MIN, and the f64 fallback
        // collapsed the cue to 00:00:00,000 / i64::MAX. A factor that
        // pushes a time out of range must be refused.
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        let err =
            scale(&mut sub, 2.0, i64::MIN).expect_err("unrepresentable scale must be refused");
        assert!(err.contains("out of range"), "{err}");
        // Factor 1.0 around the same anchor is representable (with
        // f64 rounding at that magnitude) and must not panic or wrap.
        let mut sub2 = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        scale(&mut sub2, 1.0, i64::MIN).unwrap();
        assert!(sub2.cues[0].end_ms > sub2.cues[0].start_ms);
    }

    #[test]
    fn fix_trims_overlap() {
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:05,000\nFirst.\n\n2\n00:00:04,000 --> 00:00:07,000\nSecond.\n",
        );
        let (applied, _) = apply_fix(&mut sub, &FixOptions::default()).unwrap();
        assert_eq!(sub.cues[0].end_ms, 4000 - 83);
        assert!(!applied.is_empty());
        assert!(sub.cues[0].end_ms > sub.cues[0].start_ms);
    }

    #[test]
    fn fix_enforces_gap_by_shifting() {
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:03,000\nFirst.\n\n2\n00:00:03,020 --> 00:00:05,000\nSecond.\n",
        );
        let (applied, _) = apply_fix(&mut sub, &FixOptions::default()).unwrap();
        assert_eq!(sub.cues[1].start_ms - sub.cues[0].end_ms, 83);
        assert!(!applied.is_empty());
    }

    #[test]
    fn fix_extends_short_cue_when_safe() {
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:01,400\nHi.\n\n2\n00:00:05,000 --> 00:00:07,000\nYo.\n",
        );
        let opts = FixOptions {
            extend_short_ms: Some(833),
            ..Default::default()
        };
        let (applied, _) = apply_fix(&mut sub, &opts).unwrap();
        assert_eq!(sub.cues[0].end_ms, 1833);
        assert!(!applied.is_empty());
    }

    #[test]
    fn fix_extends_zero_duration_cue() {
        // Regression (audit M5): a zero-duration cue was silently
        // skipped even though extending it is the one repair that
        // fixes its INVALID_TIME error.
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:01,000\nHi.\n\n2\n00:00:05,000 --> 00:00:07,000\nYo.\n",
        );
        let opts = FixOptions {
            extend_short_ms: Some(833),
            ..Default::default()
        };
        let (applied, _) = apply_fix(&mut sub, &opts).unwrap();
        assert_eq!(sub.cues[0].end_ms, 1833);
        assert!(!applied.is_empty());
    }

    #[test]
    fn fix_skips_inverted_cue_with_a_reason() {
        // An inverted cue (end before start) is not auto-repaired:
        // which end is wrong is unknowable. It must be reported as
        // skipped, never silently left.
        let mut sub = sub_of(
            "1\n00:00:05,000 --> 00:00:01,000\nHi.\n\n2\n00:00:06,000 --> 00:00:07,000\nYo.\n",
        );
        let opts = FixOptions {
            extend_short_ms: Some(833),
            ..Default::default()
        };
        let (_, skipped) = apply_fix(&mut sub, &opts).unwrap();
        assert!(!skipped.is_empty());
        assert_eq!(sub.cues[0].end_ms, 1000);
    }

    #[test]
    fn fix_refuses_huge_min_gap() {
        // Regression (audit H1): min_gap near i64::MAX wrapped and
        // wrote corrupt subtitles with exit 0.
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:05,000\nFirst.\n\n2\n00:00:04,000 --> 00:00:07,000\nSecond.\n",
        );
        let opts = FixOptions {
            min_gap_ms: Some(i64::MAX),
            ..Default::default()
        };
        let err = apply_fix(&mut sub, &opts).expect_err("overflowing min_gap must be refused");
        assert!(err.contains("overflows"), "{err}");
    }

    #[test]
    fn fix_refuses_huge_extend_short() {
        // Regression (audit H1): extend_short near i64::MAX wrapped
        // the end time to a negative value.
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:01,400\nHi.\n");
        let opts = FixOptions {
            extend_short_ms: Some(i64::MAX),
            ..Default::default()
        };
        let err = apply_fix(&mut sub, &opts).expect_err("overflowing extend must be refused");
        assert!(err.contains("overflows"), "{err}");
    }

    #[test]
    fn fix_options_reject_negative_parameters() {
        // Regression (audit M1): a negative min_gap EXTENDED overlaps.
        let opts = FixOptions {
            min_gap_ms: Some(-100),
            ..Default::default()
        };
        assert!(opts.validate().is_err());
        let opts2 = FixOptions {
            extend_short_ms: Some(-1),
            ..Default::default()
        };
        assert!(opts2.validate().is_err());
        assert!(FixOptions::default().validate().is_ok());
    }

    #[test]
    fn scale_refuses_collapse_to_zero_duration() {
        // Regression (audit H2): a huge factor saturated every cue to
        // i64::MAX (start == end); a tiny factor rounded every cue to
        // 00:00:00,000. Both must be refused, not written.
        let mut sub = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        assert!(scale(&mut sub, 1e308, 0).is_err());
        let mut sub2 = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        assert!(scale(&mut sub2, 0.0001, 0).is_err());
        let mut sub3 = sub_of("1\n00:00:01,000 --> 00:00:04,000\nHi.\n");
        assert!(scale(&mut sub3, 2.0, 0).is_ok());
    }

    #[test]
    fn fix_skips_extension_that_would_overlap() {
        let mut sub = sub_of(
            "1\n00:00:01,000 --> 00:00:01,400\nHi.\n\n2\n00:00:01,500 --> 00:00:03,000\nYo.\n",
        );
        let opts = FixOptions {
            extend_short_ms: Some(833),
            ..Default::default()
        };
        let (_, skipped) = apply_fix(&mut sub, &opts).unwrap();
        assert_eq!(sub.cues[0].end_ms, 1400);
        assert!(!skipped.is_empty());
    }
}
