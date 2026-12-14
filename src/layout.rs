//! Plain SRT readability pass; no rewriting words or auto-deleting duplicates.
use crate::{
    subs::{self, Format},
    timeline, util,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Inspect,
    LongOnly,
    Balance,
    Unbreak,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    output: Option<PathBuf>,
    mode: Mode,
    rows: Option<Vec<usize>>,
    max_chars: usize,
    max_lines: usize,
    max_cps: u32,
    extend: Option<Extension>,
    show_text: Option<bool>,
    profile: Option<String>,
    allow_dialogue_join: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extension {
    gap_ms: i64,
    max_duration_ms: i64,
}
pub fn schema() -> Value {
    json!({"name":"review_readability","description":"SRT: inspect or reflow within cues. Optional safe end extension to max_cps, not retiming other cues. Omit output for dry run. Select by increasing 1-based row positions. Samples capped at 100.","inputSchema":{"type":"object","additionalProperties":false,"required":["input","mode","max_chars","max_lines","max_cps"],"properties":{"input":{"type":"string"},"output":{"type":"string"},"profile":{"enum":["native","headless_43"],"description":"headless_43: approximate 5.4.0 Linux defaults only; requires 43 chars, 2 lines, balance/unbreak and no extension."},"allow_dialogue_join":{"type":"boolean","description":"headless_43 only; allow changing speaker breaks."},"show_text":{"type":"boolean","description":"Opt in to exact proposed cue text in sampled rows"},"mode":{"enum":["inspect","long_only","balance","unbreak"]},"rows":{"type":"array","minItems":1,"maxItems":100000,"uniqueItems":true,"items":{"type":"integer","minimum":1}},"max_chars":{"type":"integer","minimum":1,"maximum":200},"max_lines":{"type":"integer","minimum":1,"maximum":8},"max_cps":{"type":"integer","minimum":1,"maximum":200},"extend":{"type":"object","additionalProperties":false,"required":["gap_ms","max_duration_ms"],"properties":{"gap_ms":{"type":"integer","minimum":0,"maximum":60000},"max_duration_ms":{"type":"integer","minimum":1,"maximum":60000}}}}}})
}
fn han(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}'|'\u{20000}'..='\u{2a6df}')
}
fn flatten(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            if !(out.chars().next_back().is_some_and(han) && chars.peek().copied().is_some_and(han))
            {
                out.push(' ')
            }
        } else {
            out.push(c)
        }
    }
    out
}
fn supported(s: &str) -> bool {
    let mut tags = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(['<', '>']) {
        rest = &rest[i..];
        if !rest.starts_with('<') {
            return false;
        }
        let Some((raw, after)) = rest[1..].split_once('>') else {
            return false;
        };
        let name = raw.trim_start_matches('/');
        if !matches!(name, "b" | "i" | "u" | "s" | "B" | "I" | "U" | "S") {
            return false;
        }
        if raw.starts_with('/') {
            if raw.len() != 2 || tags.pop() != Some(name) {
                return false;
            }
        } else {
            tags.push(name)
        }
        rest = after;
    }
    tags.is_empty() && !s.contains(['{', '}', '\r', '\t', '\0'])
}
#[derive(Debug)]
struct Word<'a> {
    s: &'a str,
    n: usize,
    gap: usize,
}
fn wrap(words: &[Word<'_>], width: usize, limit: usize) -> Option<String> {
    let mut out = String::new();
    let mut used = 0;
    let mut lines = 1;
    for w in words {
        if w.n > width {
            return None;
        }
        if used > 0 {
            if used + w.n + w.gap > width {
                lines += 1;
                if lines > limit {
                    return None;
                }
                out.push('\n');
                used = 0
            } else if w.gap > 0 {
                out.push(' ');
                used += 1
            }
        }
        out.push_str(w.s);
        used += w.n;
    }
    Some(out)
}
fn reflow(s: &str, j: &Job) -> Result<String, &'static str> {
    let visible = subs::strip_markup(s);
    if visible
        .lines()
        .any(|l| l.trim_start().starts_with(['-', '–', '—', '•', '♪']))
    {
        return Err("dialogue_or_lyrics");
    }
    if s.lines().any(|l| l.trim() != l || l.contains("  ")) {
        return Err("spacing");
    }
    let flat = flatten(s);
    let mut words = Vec::new();
    for chunk in flat.split(' ') {
        let mut start = 0;
        let mut prior = false;
        for (pos, c) in chunk.char_indices() {
            if prior && han(c) {
                let a = &chunk[start..pos];
                words.push(Word {
                    s: a,
                    n: subs::strip_markup(a).chars().count(),
                    gap: usize::from(start == 0),
                });
                start = pos;
            }
            prior = han(c);
        }
        let a = &chunk[start..];
        let n = subs::strip_markup(a).chars().count();
        if n == 0 {
            return Err("isolated_markup");
        }
        words.push(Word {
            s: a,
            n,
            gap: usize::from(start == 0),
        });
    }
    let limit = if j.mode == Mode::Unbreak {
        1
    } else {
        j.max_lines
    };
    let mut result = wrap(&words, j.max_chars, limit).ok_or("no_safe_break")?;
    let min_lines = result.lines().count();
    if min_lines > 1 {
        let (mut lo, mut hi) = (1, j.max_chars);
        while lo < hi {
            let m = (hi + lo) / 2;
            if let Some(v) = wrap(&words, m, min_lines) {
                hi = m;
                result = v
            } else {
                lo = m + 1
            }
        }
    }
    if flatten(&result) != flat || result.chars().count() > subs::MAX_CUE_CHARS {
        return Err("ambiguous_break");
    }
    Ok(result)
}
fn too_long(s: &str, j: &Job) -> bool {
    s.lines().count() > j.max_lines
        || s.lines()
            .any(|l| subs::strip_markup(l).chars().count() > j.max_chars)
}
fn needed(s: &str, cps: u32) -> i64 {
    let count = subs::strip_markup(s).chars().filter(|c| *c != '\n').count();
    (count * 1000).div_ceil(cps as usize) as i64
}
// Narrow empirical SeConv 5.4.0 Linux preset. No reference binary, language
// detector, bundled dictionary, font renderer or text normalization at runtime.
fn first_fit(raw: &str, job: &Job) -> Result<String, String> {
    if !supported(raw)
        || raw
            .chars()
            .any(|c| c.is_whitespace() && !matches!(c, ' ' | '\n'))
        || raw.lines().any(|s| s.trim() != s || s.contains("  "))
        || ["</i>\n<i>", "\n</", "<B>", "<I>", "<U>", "<S>"]
            .iter()
            .any(|pair| raw.contains(pair))
        || raw.contains('♪')
    {
        return Err("profile refuses ambiguous spacing, lyrics or markup".into());
    }
    let plain = subs::strip_markup(raw);
    let speaker = plain.lines().any(|l| l.starts_with(['-', '–', '—', '•']));
    let flat = raw.replace('\n', " ");
    let mut output = flat.clone();
    if job.mode == Mode::Balance {
        let words: Vec<&str> = flat.split(' ').collect();
        let clean: Vec<String> = words.iter().map(|s| subs::strip_markup(s)).collect();
        if clean.iter().any(String::is_empty) {
            return Err("profile requires attached markup".into());
        }
        // Merge threshold is in visible text elements; candidate widths
        // below are instead UTF-16 units. Those counts differ for scripts
        // with combining marks and for supplementary-plane characters.
        let elements = unicode_segmentation::UnicodeSegmentation::graphemes(plain.as_str(), true)
            .filter(|g| {
                !matches!(
                    *g,
                    "\u{200b}"
                        | "\u{feff}"
                        | "\u{200e}"
                        | "\u{200f}"
                        | "\u{202a}"
                        | "\u{202b}"
                        | "\u{202c}"
                        | "\u{202d}"
                        | "\u{202e}"
                )
            })
            .count();
        let length = clean
            .iter()
            .map(|s| s.encode_utf16().count())
            .sum::<usize>()
            + words.len()
            - 1;
        let mut count = 0usize;
        let mut best = None;
        let mut score = u8::MAX;
        for i in 1..words.len() {
            let prev = &clean[i - 1];
            count += prev.encode_utf16().count() + usize::from(i > 1);
            let dialogue = clean[i].starts_with('-')
                && prev.ends_with(['?', '!', '.', '…', '؟', '。', '！', '？']);
            if !dialogue
                && ((elements < 33 && length <= 43) || count > 43 || length - count - 1 > 43)
            {
                continue;
            }
            if matches!(prev.to_ascii_lowercase().as_str(), "dr." | "mr.") && i > 1 {
                continue;
            }
            // The v5.4.0 default does not prioritize commas.
            let key = u8::from(!dialogue);
            if key < score {
                score = key;
                best = Some(i)
            }
        }
        if let Some(i) = best {
            output = format!("{}\n{}", words[..i].join(" "), words[i..].join(" "))
        }
        if subs::strip_markup(&output)
            .lines()
            .any(|l| l.encode_utf16().count() > 43)
        {
            return Err("no two-line 43-unit fit; choose default profile for review".into());
        }
    }
    if speaker && raw.contains('\n') && output != raw && !job.allow_dialogue_join.unwrap_or(false) {
        return Err(
            "possible speaker boundary change: review and explicitly allow_dialogue_join".into(),
        );
    }
    if output.replace('\n', " ") != flat {
        return Err("text preservation failed".into());
    }
    Ok(output)
}

pub fn run(args: &Value) -> Result<Value, String> {
    if args
        .as_object()
        .is_none_or(|m| m.values().any(Value::is_null))
    {
        return Err("omit unused fields".into());
    }
    let j: Job = serde_json::from_value(args.clone()).map_err(|_| "invalid readability policy")?;
    if !(1..=200).contains(&j.max_chars)
        || !(1..=8).contains(&j.max_lines)
        || !(1..=200).contains(&j.max_cps)
        || j.extend.as_ref().is_some_and(|v| {
            !(0..=60000).contains(&v.gap_ms) || !(1..=60000).contains(&v.max_duration_ms)
        })
        || j.mode == Mode::Inspect && (j.output.is_some() || j.extend.is_some())
        || Format::from_path(&j.input) != Some(Format::Srt)
        || j.output.as_ref().is_some_and(|p| {
            Format::from_path(p) != Some(Format::Srt) || p.try_exists().unwrap_or(true)
        })
    {
        return Err("invalid SRT paths, limits or inspect options".into());
    }
    let headless = match j.profile.as_deref().unwrap_or("native") {
        "native" if j.allow_dialogue_join.is_none() => false,
        "headless_43"
            if j.max_chars == 43
                && j.max_lines == 2
                && j.extend.is_none()
                && matches!(j.mode, Mode::Balance | Mode::Unbreak) =>
        {
            true
        }
        _ => {
            return Err(
                "invalid profile: headless_43 requires balance/unbreak at 43x2 without extend"
                    .into(),
            );
        }
    };
    let mut speaker_changes = 0usize;
    let mut sub = subs::parse(
        &util::read_capped_text(&j.input, subs::MAX_FILE_BYTES)?,
        Format::Srt,
    )?;
    let n = sub.cues.len();
    if n == 0
        || !sub.warnings.is_empty()
        || sub
            .cues
            .iter()
            .any(|c| c.start_ms < 0 || c.start_ms >= c.end_ms)
        || sub.cues.windows(2).any(|w| w[0].start_ms > w[1].start_ms)
    {
        return Err("need ordered, unambiguous SRT".into());
    }
    let mut chosen = vec![true; n];
    if let Some(v) = &j.rows {
        if v.is_empty() || v[0] == 0 || v[v.len() - 1] > n || v.windows(2).any(|w| w[0] >= w[1]) {
            return Err("need increasing row positions".into());
        }
        chosen.fill(false);
        for i in v {
            chosen[*i - 1] = true
        }
    }
    let mut samples = Vec::new();
    let mut totals = [0usize; 9];
    let mut repeated = vec![false; n];
    let mut previous = None;
    for (i, c) in sub.cues.iter().enumerate() {
        let plain = subs::strip_markup(&c.text);
        if !supported(&c.text) || plain.trim().is_empty() {
            previous = None;
            continue;
        }
        // Keep single-scalar case mappings only. Do not conflate ß with SS.
        let key: String = plain
            .chars()
            .map(|c| {
                let mut upper = c.to_uppercase();
                let a = upper.next().unwrap_or(c);
                if upper.next().is_none() { a } else { c }
            })
            .collect();
        if previous.as_ref() == Some(&key) {
            repeated[i] = true;
            repeated[i - 1] = true;
        }
        previous = Some(key);
    }
    let mut flagged = 0usize;
    for i in 0..n {
        let next = sub.cues.get(i + 1).map(|c| c.start_ms);
        let c = &mut sub.cues[i];
        c.index = i + 1;
        let known = supported(&c.text);
        let duplicate = repeated[i];
        if !chosen[i] {
            continue;
        }
        let original = c.text.clone();
        let old_end = c.end_ms;
        let long = too_long(&original, &j);
        let fast = needed(&original, j.max_cps) > c.duration_ms();
        let mut reason = None;
        if headless {
            c.text = first_fit(&original, &j).map_err(|e| format!("row {}: {e}", i + 1))?;
            if c.text != original
                && original.contains('\n')
                && subs::strip_markup(&original)
                    .lines()
                    .any(|l| l.starts_with(['-', '–', '—', '•']))
            {
                speaker_changes += 1
            }
        } else if !known {
            reason = Some("unsupported_markup")
        } else if j.mode != Mode::Inspect && (long || j.mode != Mode::LongOnly) {
            match reflow(&original, &j) {
                Ok(v) => c.text = v,
                Err(r) => reason = Some(r),
            }
        }
        let required = needed(&c.text, j.max_cps);
        if known
            && required > c.duration_ms()
            && let Some(e) = &j.extend
        {
            let end = c.start_ms.checked_add(required);
            if required <= e.max_duration_ms
                && let Some(t) = end
                && next.is_none_or(|ns| t <= ns - e.gap_ms)
            {
                c.end_ms = t
            } else if reason.is_none() {
                reason = Some("duration_or_gap")
            }
        }
        let long_after = too_long(&c.text, &j);
        let fast_after = required > c.duration_ms();
        let flags = [
            long,
            fast,
            duplicate,
            c.text != original,
            c.end_ms != old_end,
            long_after,
            fast_after,
            reason.is_some(),
            true,
        ];
        for (k, b) in flags.iter().enumerate() {
            totals[k] += usize::from(*b)
        }
        if flags[..8].contains(&true) {
            flagged += 1;
            if samples.len() >= 100 {
                continue;
            }
            samples.push(json!({"row":i+1,"too_long":long,"too_fast":fast,"duplicate":duplicate,"old_end_ms":old_end,"end_ms":c.end_ms,"line_lengths":c.text.lines().map(|l|subs::strip_markup(l).chars().count()).collect::<Vec<_>>(),"changed_text":original!=c.text,"proposed_text":j.show_text.unwrap_or(false).then_some(&c.text),"long_after":long_after,"fast_after":fast_after,"review":reason}));
        }
    }
    let s = subs::to_srt(&sub);
    if s.len() as u64 > subs::MAX_FILE_BYTES || subs::parse(&s, Format::Srt)?.cues != sub.cues {
        return Err("readability output cannot round-trip".into());
    }
    if let Some(p) = &j.output {
        timeline::publish(p, &s)?
    }
    let [
        long,
        fast,
        duplicates,
        reflowed,
        extended,
        long_after,
        fast_after,
        review,
        selected,
    ] = totals;
    Ok(
        json!({"profile":j.profile.as_deref().unwrap_or("native"),"speaker_changes":speaker_changes,"preview":j.output.is_none(),"selected":selected,"long_before":long,"fast_before":fast,"duplicates":duplicates,"reflowed":reflowed,"extended":extended,"long_after":long_after,"fast_after":fast_after,"review":review,"rows":samples,"sample_cap":100,"flagged_rows":flagged,"truncated":flagged>100}),
    )
}
