//! File-level SRT split and join, with a no-write preview by default.
use crate::{
    subs::{self, Cue, Format},
    timeline, util,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Job {
    Split {
        input: PathBuf,
        output_dir: Option<PathBuf>,
        mode: Basis,
        parts: Option<usize>,
        cuts_ms: Option<Vec<i64>>,
        rebase: Option<bool>,
    },
    Join {
        inputs: Vec<PathBuf>,
        output: Option<PathBuf>,
        mode: Mode,
        gap_ms: Option<i64>,
        offsets_ms: Option<Vec<i64>>,
    },
}
#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Basis {
    Lines,
    Characters,
    Time,
    Cuts,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Keep,
    Append,
    Offsets,
}
pub fn schema() -> Value {
    let path = json!({"type":"string","minLength":1});
    json!({"name":"subtitle_parts","description":"UTF-8 SRT. Preview by omitting output_dir/output. Split lines, characters or time needs parts; cuts needs cuts_ms, intact cues by start. Join keep (stable chronological), append (previous last end + optional gap_ms, preserve leading silence) or offsets (one signed offsets_ms per file).","inputSchema":{"type":"object","oneOf":[
    {"type":"object","additionalProperties":false,"required":["action","input","mode"],"properties":{"action":{"const":"split"},"input":path,"output_dir":path,"mode":{"enum":["lines","characters","time","cuts"]},"parts":{"type":"integer","minimum":2,"maximum":100},"rebase":{"type":"boolean"},"cuts_ms":{"type":"array","minItems":1,"maxItems":99,"items":{"type":"integer","minimum":1}}}},
    {"type":"object","additionalProperties":false,"required":["action","inputs","mode"],"properties":{"action":{"const":"join"},"inputs":{"type":"array","minItems":2,"maxItems":100,"items":path},"output":path,"mode":{"enum":["keep","append","offsets"]},"gap_ms":{"type":"integer","minimum":0},"offsets_ms":{"type":"array","minItems":2,"maxItems":100,"items":{"type":"integer"}}}}
    ]}})
}
fn srt(path: &Path) -> bool {
    subs::Format::from_path(path) == Some(Format::Srt)
}
fn load(p: &Path, budget: &mut u64) -> Result<Vec<Cue>, String> {
    if !srt(p) {
        return Err("need .srt input".into());
    }
    let raw = util::read_capped_text(p, *budget)?;
    *budget -= raw.len() as u64;
    let t = subs::parse(&raw, Format::Srt)?;
    if !t.warnings.is_empty()
        || t.cues.is_empty()
        || t.cues
            .iter()
            .any(|c| c.start_ms < 0 || c.start_ms >= c.end_ms)
        || t.cues.windows(2).any(|x| x[0].start_ms > x[1].start_ms)
    {
        return Err("need nonempty ordered SRT with positive durations and unique indices".into());
    }
    Ok(t.cues)
}
fn encode(mut rows: Vec<Cue>) -> Result<String, String> {
    for (i, c) in rows.iter_mut().enumerate() {
        c.index = i + 1
    }
    let sub = subs::Subtitle {
        format: Format::Srt,
        cues: rows,
        ass_info: vec![],
        ass_styles: vec![],
        warnings: vec![],
    };
    let s = subs::to_srt(&sub);
    if s.len() as u64 > subs::MAX_FILE_BYTES || subs::parse(&s, Format::Srt)?.cues != sub.cues {
        return Err("output cannot round-trip".into());
    }
    Ok(s)
}
fn shift(c: &mut Cue, ms: i64) -> Result<(), String> {
    c.start_ms = c
        .start_ms
        .checked_add(ms)
        .filter(|t| *t >= 0)
        .ok_or("invalid shifted start")?;
    c.end_ms = c.end_ms.checked_add(ms).ok_or("invalid shifted end")?;
    Ok(())
}
fn boundaries(
    rows: &[Cue],
    basis: Basis,
    n: Option<usize>,
    cuts: Option<Vec<i64>>,
) -> Result<Vec<usize>, String> {
    let len = rows.len();
    let mut points = vec![0];
    if basis == Basis::Cuts {
        let cuts = cuts.ok_or("cuts mode needs cuts_ms")?;
        if n.is_some()
            || !(1..100).contains(&cuts.len())
            || cuts[0] <= 0
            || cuts.windows(2).any(|x| x[0] >= x[1])
        {
            return Err("need 1..99 increasing positive cuts and no parts".into());
        }
        for cut in cuts {
            let i = rows.partition_point(|c| c.start_ms < cut);
            if i <= *points.last().unwrap() || i == len {
                return Err("cut creates an empty part".into());
            }
            points.push(i)
        }
    } else {
        let n = n.ok_or("need parts")?;
        if cuts.is_some() || !(2..=100).contains(&n) || n > len {
            return Err("need 2..100 parts, at most one per cue; no cuts_ms".into());
        }
        let mut chars = Vec::new();
        let mut sum = 0;
        if basis == Basis::Characters {
            for c in rows {
                sum += subs::strip_markup(&c.text).encode_utf16().count();
                chars.push(sum)
            }
        }
        let start = i128::from(rows[0].start_ms);
        let span = i128::from(rows[len - 1].end_ms) - start;
        for k in 1..n {
            let lo = points[k - 1] + 1;
            let hi = len - (n - k);
            // Partition before a cue, never inside it. Clamp to guarantee all parts exist.
            let p = match basis {
                Basis::Lines => k * (len / n),
                Basis::Characters => {
                    let base = if k == 1 { 0 } else { chars[points[k - 1] - 1] };
                    chars.partition_point(|&v| v <= base + sum / n + 4)
                }
                Basis::Time => rows.partition_point(|c| {
                    (i128::from(c.start_ms) - start + 10) * n as i128 <= span * k as i128
                }),
                Basis::Cuts => unreachable!(),
            };
            points.push(p.clamp(lo, hi));
        }
    }
    points.push(len);
    Ok(points)
}
fn save_parts(dir: &Path, outputs: &[(String, String)]) -> Result<(), String> {
    fs::create_dir(dir).map_err(|_| "need a new output directory under an existing parent")?;
    let mut created = Vec::new();
    let result = (|| -> std::io::Result<()> {
        for (name, text) in outputs {
            let path = dir.join(name);
            let mut f = fs::File::create_new(&path)?;
            created.push(path);
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let mut clean = true;
        for p in created {
            clean &= fs::remove_file(p).is_ok();
        }
        clean &= fs::remove_dir(dir).is_ok();
        return Err(if clean {
            "split write failed; rolled back"
        } else {
            "split write failed; inspect incomplete new directory"
        }
        .into());
    }
    Ok(())
}
pub fn run(args: &Value) -> Result<Value, String> {
    if args
        .as_object()
        .is_none_or(|m| m.values().any(Value::is_null))
    {
        return Err("omit unused fields; no nulls".into());
    }
    let job: Job = serde_json::from_value(args.clone()).map_err(|_| "invalid parts job")?;
    let mut budget = subs::MAX_FILE_BYTES;
    match job {
        Job::Split {
            input,
            output_dir,
            mode,
            parts,
            cuts_ms,
            rebase,
        } => {
            let rows = load(&input, &mut budget)?;
            let points = boundaries(&rows, mode, parts, cuts_ms)?;
            let mut outputs = Vec::new();
            let mut details = Vec::new();
            for (i, p) in points.windows(2).enumerate() {
                let mut slice = rows[p[0]..p[1]].to_vec();
                let origin = if rebase.unwrap_or(false) {
                    slice[0].start_ms
                } else {
                    0
                };
                for c in &mut slice {
                    shift(c, -origin)?;
                }
                let name = format!("part-{:03}.srt", i + 1);
                details.push(json!({"name":name,"first_row":p[0]+1,"last_row":p[1],"restore_ms":origin,"start_ms":slice[0].start_ms,"end_ms":slice.iter().map(|c|c.end_ms).max()}));
                outputs.push((name, encode(slice)?));
            }
            if let Some(path) = &output_dir {
                save_parts(path, &outputs)?
            }
            Ok(json!({"preview":output_dir.is_none(),"cue_count":rows.len(),"parts":details}))
        }
        Job::Join {
            inputs,
            output,
            mode,
            gap_ms,
            offsets_ms,
        } => {
            if !(2..=100).contains(&inputs.len())
                || output
                    .as_ref()
                    .is_some_and(|p| !srt(p) || p.try_exists().unwrap_or(true))
            {
                return Err("need 2..100 inputs and new .srt output".into());
            }
            if gap_ms.is_some_and(|v| mode != Mode::Append || v < 0)
                || match &offsets_ms {
                    Some(v) => mode != Mode::Offsets || v.len() != inputs.len(),
                    None => mode == Mode::Offsets,
                }
            {
                return Err("gap_ms only for append, nonnegative; offsets mode needs exactly one signed offset per input".into());
            }
            let mut all: Vec<Cue> = Vec::new();
            let mut deltas = Vec::new();
            for (i, path) in inputs.iter().enumerate() {
                let mut rows = load(path, &mut budget)?;
                if all.len() + rows.len() > subs::MAX_CUES {
                    return Err("too many joined cues".into());
                }
                let delta = match mode {
                    Mode::Append if i > 0 => all
                        .last()
                        .ok_or("empty file")?
                        .end_ms
                        .checked_add(gap_ms.unwrap_or(0))
                        .ok_or("gap overflow")?,
                    Mode::Offsets => offsets_ms.as_ref().ok_or("missing offsets")?[i],
                    _ => 0,
                };
                deltas.push(delta);
                for c in &mut rows {
                    shift(c, delta)?;
                }
                all.append(&mut rows);
            }
            if mode != Mode::Append {
                all.sort_by_key(|c| c.start_ms)
            }
            let report = json!({"preview":output.is_none(),"cue_count":all.len(),"offsets_ms":deltas,"start_ms":all[0].start_ms,"end_ms":all.iter().map(|c|c.end_ms).max(),"adjacent_overlaps":all.windows(2).filter(|x|x[0].end_ms>x[1].start_ms).count()});
            let s = encode(all)?;
            if let Some(path) = output {
                timeline::publish(&path, &s)?
            }
            Ok(report)
        }
    }
}
