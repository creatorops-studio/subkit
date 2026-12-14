//! Native SRT timeline operations. Rows are 1-based positions, not SRT IDs.
use crate::{subs, util};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, io::Write, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    output: Option<PathBuf>,
    first: Option<usize>,
    last: Option<usize>,
    rows: Option<Vec<usize>>,
    edit: Edit,
}
#[derive(Deserialize, Clone, Copy)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Shift {
        ms: i64,
    },
    Nudge {
        frames: i32,
        fps_num: u32,
        fps_den: u32,
    },
    SameText {
        max_gap_ms: u32,
    },
    SameTime {
        tolerance_ms: u32,
    },
}
pub fn schema() -> Value {
    let row = json!({"type":"integer","minimum":1});
    let ms = json!({"type":"integer","minimum":0,"maximum":60000});
    let rate = json!({"type":"integer","minimum":1,"maximum":1000000});
    json!({"name":"edit_timeline","description":"SRT 1-based inclusive positions; choose first/last or strictly increasing rows, never both. Omit output for dry run. New .srt output only. Nudge at 1–240 fps, rounding once. Same-text merges exact consecutive strings; same-time stacks lines.","inputSchema":{"type":"object","additionalProperties":false,"required":["input","edit"],"properties":{"input":{"type":"string"},"output":{"type":"string"},"first":row,"last":row,"rows":{"type":"array","minItems":1,"maxItems":100000,"uniqueItems":true,"items":row},"edit":{"oneOf":[
    {"type":"object","additionalProperties":false,"required":["kind","ms"],"properties":{"kind":{"const":"shift"},"ms":{"type":"integer","minimum":-359999999,"maximum":359999999}}},
    {"type":"object","additionalProperties":false,"required":["kind","frames","fps_num","fps_den"],"properties":{"kind":{"const":"nudge"},"frames":{"type":"integer","minimum":-2147483648i64,"maximum":2147483647},"fps_num":rate,"fps_den":rate}},
    {"type":"object","additionalProperties":false,"required":["kind","max_gap_ms"],"properties":{"kind":{"const":"same_text"},"max_gap_ms":ms}},
    {"type":"object","additionalProperties":false,"required":["kind","tolerance_ms"],"properties":{"kind":{"const":"same_time"},"tolerance_ms":ms}}
    ]}}}})
}
fn delta(edit: Edit) -> Result<i64, String> {
    match edit {
        Edit::Shift { ms } if ms == 0 || ms.unsigned_abs() > 359999999 => {
            Err("need nonzero offset below 100 hours".into())
        }
        Edit::Shift { ms } => Ok(ms),
        Edit::Nudge {
            frames,
            fps_num: n,
            fps_den: d,
        } => {
            if n == 0
                || d == 0
                || n > 1_000_000
                || d > 1_000_000
                || n < d
                || n > 240 * d
                || frames == 0
            {
                return Err("need nonzero frames and 1..240 fps, positive terms <=1000000".into());
            }
            let total = i128::from(frames) * 1000 * i128::from(d);
            Ok(((total.abs() + i128::from(n / 2)) / i128::from(n) * total.signum()) as i64)
        }
        Edit::SameTime { tolerance_ms: v } | Edit::SameText { max_gap_ms: v } if v > 60000 => {
            Err("limit is 60000 ms".into())
        }
        _ => Ok(0),
    }
}
fn validate(cues: &[subs::Cue]) -> Result<(), String> {
    if cues.is_empty()
        || cues
            .iter()
            .any(|c| c.start_ms < 0 || c.start_ms >= c.end_ms)
        || cues.windows(2).any(|c| c[0].start_ms > c[1].start_ms)
    {
        return Err("need positive durations and ordered nonnegative starts".into());
    }
    Ok(())
}
pub(crate) fn publish(path: &std::path::Path, s: &str) -> Result<(), String> {
    let tmp = path.with_file_name(format!(".subkit-timeline-{}.tmp", std::process::id()));
    if tmp == path {
        return Err("reserved path".into());
    }
    let mut f = fs::File::create_new(&tmp).map_err(|_| "cannot reserve staging file")?;
    let written = f.write_all(s.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    let status = written.and_then(|_| fs::hard_link(&tmp, path));
    let _ = fs::remove_file(tmp);
    status.map_err(|_| "need writable directory, hardlink support and unused output".into())
}
pub fn run(args: &Value) -> Result<Value, String> {
    if args
        .as_object()
        .is_none_or(|m| m.values().any(Value::is_null))
    {
        return Err("omit unused fields; no nulls".into());
    }
    let job: Job = serde_json::from_value(args.clone()).map_err(|_| "invalid timeline job")?;
    if subs::Format::from_path(&job.input) != Some(subs::Format::Srt)
        || job.output.as_ref().is_some_and(|p| {
            subs::Format::from_path(p) != Some(subs::Format::Srt) || p.try_exists().unwrap_or(true)
        })
    {
        return Err("need .srt input and an unused .srt output".into());
    }
    let ms = delta(job.edit)?;
    let text = util::read_capped_text(&job.input, subs::MAX_FILE_BYTES)?;
    let mut sub = subs::parse(&text, subs::Format::Srt)?;
    validate(&sub.cues)?;
    if !sub.warnings.is_empty() {
        return Err("ambiguous SRT input".into());
    }
    let count = sub.cues.len();
    let mut mask = vec![false; count + 1];
    let (first, last) = if let Some(rows) = job.rows {
        if job.first.is_some()
            || job.last.is_some()
            || rows.is_empty()
            || rows[0] == 0
            || rows.windows(2).any(|p| p[0] >= p[1])
            || rows[rows.len() - 1] > count
        {
            return Err(
                "rows must be strictly increasing 1-based positions, without first/last".into(),
            );
        }
        for &r in &rows {
            mask[r] = true
        }
        (rows[0], rows[rows.len() - 1])
    } else {
        let first = job.first.unwrap_or(1);
        let last = job.last.unwrap_or(count);
        if first == 0 || last < first || last > count {
            return Err("invalid inclusive row range".into());
        }
        mask[first..=last].fill(true);
        (first, last)
    };
    let mut out: Vec<subs::Cue> = Vec::with_capacity(count);
    let mut anchor = (0, 0);
    let mut changes = Vec::new();
    let mut changed = 0;
    for (i, mut c) in sub.cues.into_iter().enumerate() {
        let row = i + 1;
        if mask[row] {
            if ms != 0 {
                c.start_ms = c.start_ms.checked_add(ms).ok_or("timestamp overflow")?;
                c.end_ms = c.end_ms.checked_add(ms).ok_or("timestamp overflow")?;
                changed += 1;
            } else {
                if mask[row - 1] {
                    let prev = out.last_mut().ok_or("missing previous row")?;
                    let merge = match job.edit {
                        Edit::SameText { max_gap_ms } => {
                            prev.text == c.text && c.start_ms - prev.end_ms <= i64::from(max_gap_ms)
                        }
                        Edit::SameTime { tolerance_ms: t } => {
                            c.start_ms - anchor.0 <= i64::from(t)
                                && (c.end_ms - anchor.1).abs() <= i64::from(t)
                        }
                        _ => false,
                    };
                    if merge {
                        if matches!(job.edit, Edit::SameTime { .. }) {
                            prev.text.push('\n');
                            prev.text.push_str(&c.text);
                            if prev.text.lines().count() > subs::MAX_LINES_PER_CUE
                                || prev.text.chars().count() > subs::MAX_CUE_CHARS
                            {
                                return Err("merged text exceeds SRT limits".into());
                            }
                        }
                        prev.end_ms = prev.end_ms.max(c.end_ms);
                        changed += 1;
                        if changes.len() < 100 {
                            changes.push(json!({"source_row":row,"into_row":out.len()}));
                        }
                        continue;
                    }
                }
                anchor = (c.start_ms, c.end_ms);
            }
        }
        c.index = out.len() + 1;
        out.push(c)
    }
    validate(&out)?;
    sub.cues = out;
    let s = subs::to_srt(&sub);
    if s.len() as u64 > subs::MAX_FILE_BYTES || subs::parse(&s, subs::Format::Srt)?.cues != sub.cues
    {
        return Err("timeline output cannot round-trip".into());
    }
    if let Some(p) = &job.output {
        publish(p, &s)?
    }
    Ok(
        json!({"preview":job.output.is_none(),"first":first,"last":last,"selected_rows":mask.iter().filter(|b|**b).count(),"delta_ms":ms,"before":count,"after":sub.cues.len(),"changed_rows":changed,"merges":changes,"truncated":count-sub.cues.len()>100,"adjacent_overlaps":sub.cues.windows(2).filter(|p|p[0].end_ms>p[1].start_ms).count()}),
    )
}
