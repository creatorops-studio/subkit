//! Native plain-text .sub interchange. Never guess format or a frame rate.
use crate::{
    subs::{self, Cue, Format},
    timeline, util,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    output: PathBuf,
    format: String,
    fps_num: Option<u32>,
    fps_den: Option<u32>,
}
const BAD: &str =
    "unsupported or malformed plain-text .sub; check format, timing and style markers";
const LIMIT: i64 = 359_999_999;
const HEADER: &str = "[INFORMATION]\n[TITLE]\n[AUTHOR]\n[SOURCE]\n[PRG]\n[FILEPATH]\n[DELAY]0\n[CD TRACK]0\n[COMMENT]\n[END INFORMATION]\n[SUBTITLE]\n[COLF]&H000000,[STYLE]bd,[SIZE]25,[FONT]Arial\n";
pub fn schema() -> Value {
    let rate = json!({"type":"integer","minimum":1,"maximum":1000000});
    json!({"name":"convert_legacy","description":"Plain UTF-8 SRT ↔ .sub. Use microdvd with fps_num/fps_den (1–240 fps), subviewer2 without. Existing outputs refused. Metadata not retained.","inputSchema":{"type":"object","additionalProperties":false,"required":["input","output","format"],"properties":{"input":{"type":"string"},"output":{"type":"string"},"format":{"enum":["microdvd","subviewer2"]},"fps_num":rate,"fps_den":rate}}})
}
#[derive(Clone, Copy)]
struct Rate {
    n: i64,
    d: i64,
}
fn round(a: i64, b: i64) -> i64 {
    // Non-negative, nearest ties to even.
    let x = a / b;
    let r = 2 * (a % b);
    x + i64::from(r > b || (r == b && x % 2 == 1))
}
impl Rate {
    fn frame(self, t: i64) -> i64 {
        round(t * self.n, 1000 * self.d)
    }
    fn time(self, f: i64) -> Result<i64, String> {
        if f > self.frame(LIMIT) {
            return Err(BAD.into());
        }
        let t = round(f * 1000 * self.d, self.n);
        if t > LIMIT {
            return Err(BAD.into());
        }
        Ok(t)
    }
    fn header(self, s: &str) -> Result<(), String> {
        let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
        if whole.len() > 3
            || frac.len() > 6
            || s.ends_with('.')
            || !frac.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(BAD.into());
        }
        let scale = 10i64.pow(frac.len() as u32);
        // Permit conventional 23.976 for 24000/1001, not 24 for 23.976.
        let declared = decimal(whole)? * scale + if frac.is_empty() { 0 } else { decimal(frac)? };
        if declared != round(self.n * scale, self.d)
            || (declared * self.d - self.n * scale).abs() * 1000 > scale * self.d
        {
            return Err("declared MicroDVD frame rate conflicts with job".into());
        }
        Ok(())
    }
}
fn decimal(s: &str) -> Result<i64, String> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(BAD.into());
    }
    s.parse().map_err(|_| BAD.into())
}
fn timecode(s: &str) -> Result<i64, String> {
    let (h, rest) = s.split_once(':').ok_or(BAD)?;
    let (m, rest) = rest.split_once(':').ok_or(BAD)?;
    let (v, c) = rest.split_once('.').ok_or(BAD)?;
    if h.len() != 2 || m.len() != 2 || v.len() != 2 || (c.len() != 2 && c != "100") {
        return Err(BAD.into());
    }
    let (h, m, v, c) = (decimal(h)?, decimal(m)?, decimal(v)?, decimal(c)?);
    if m >= 60 || v >= 60 {
        return Err(BAD.into());
    }
    Ok(((h * 60 + m) * 60 + v) * 1000 + c * 10)
}
fn clock(ms: i64) -> String {
    let c = round(ms, 10);
    format!(
        "{:02}:{:02}:{:02}.{:02}",
        c / 360000,
        c / 6000 % 60,
        c / 100 % 60,
        c % 100
    )
}
fn text_ok(s: &str) -> bool {
    !s.contains(['{', '}', '|', '<', '>', '\r', '\0'])
        && ![
            "[br]",
            "[colf]",
            "[style]",
            "[size]",
            "[font]",
            "[subtitle]",
            "[delay]",
        ]
        .iter()
        .any(|k| s.to_ascii_lowercase().contains(k))
        && !s.is_empty()
        && s.split('\n').all(|l| !l.trim().is_empty())
}
fn check(rows: &[Cue]) -> Result<(), String> {
    if rows.is_empty()
        || rows.len() > subs::MAX_CUES
        || rows.windows(2).any(|v| v[0].start_ms > v[1].start_ms)
        || rows.iter().any(|c| {
            c.start_ms < 0
                || c.start_ms >= c.end_ms
                || c.end_ms > LIMIT
                || !text_ok(&c.text)
                || c.text.lines().count() > subs::MAX_LINES_PER_CUE
                || c.text.chars().count() > subs::MAX_CUE_CHARS
        })
    {
        return Err(
            "need ordered plain text and positive durations below 100 hours at target precision"
                .into(),
        );
    }
    Ok(())
}
fn parse(input: &str, rate: Option<Rate>) -> Result<Vec<Cue>, String> {
    let mut lines = input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .lines()
        .peekable();
    let mut out = Vec::new();
    if rate.is_none() {
        if lines.next() != Some("[INFORMATION]") {
            return Err(BAD.into());
        }
        loop {
            let l = lines.next().ok_or(BAD)?;
            if l == "[END INFORMATION]" {
                break;
            }
            if !l.is_empty()
                && l != "[DELAY]0"
                && ![
                    "[TITLE]",
                    "[AUTHOR]",
                    "[SOURCE]",
                    "[PRG]",
                    "[FILEPATH]",
                    "[CD TRACK]",
                    "[COMMENT]",
                ]
                .iter()
                .any(|k| l.starts_with(k))
            {
                return Err(BAD.into());
            }
        }
        if lines.next() != Some("[SUBTITLE]") {
            return Err(BAD.into());
        }
        if lines.peek().is_some_and(|s| s.starts_with("[COLF]")) {
            lines.next();
        }
    }
    let mut header = false;
    while let Some(l) = lines.next() {
        if l.is_empty() {
            continue;
        }
        if out.len() >= subs::MAX_CUES {
            return Err(BAD.into());
        }
        let (a, b, text) = if let Some(r) = rate {
            let (a, rest) = l
                .strip_prefix('{')
                .ok_or(BAD)?
                .split_once("}{")
                .ok_or(BAD)?;
            let (b, t) = rest.split_once('}').ok_or(BAD)?;
            let (a, b) = (decimal(a)?, decimal(b)?);
            if out.is_empty() && !header && a == b && a <= 1 {
                r.header(t)?;
                header = true;
                continue;
            }
            (r.time(a)?, r.time(b)?, t.replace('|', "\n"))
        } else {
            let (a, b) = l.split_once(',').ok_or(BAD)?;
            let t = lines.next().ok_or(BAD)?;
            if lines.peek().is_some_and(|s| !s.is_empty()) {
                return Err(BAD.into());
            }
            (timecode(a)?, timecode(b)?, t.replace("[br]", "\n"))
        };
        out.push(Cue {
            index: out.len() + 1,
            start_ms: a,
            end_ms: b,
            text,
            style: None,
            raw_text: None,
        })
    }
    check(&out)?;
    Ok(out)
}
pub fn run(args: &Value) -> Result<Value, String> {
    if args
        .as_object()
        .is_none_or(|m| m.values().any(Value::is_null))
    {
        return Err(BAD.into());
    }
    let j: Job =
        serde_json::from_value(args.clone()).map_err(|_| "invalid legacy conversion job")?;
    let r = match (j.format.as_str(), j.fps_num, j.fps_den) {
        ("microdvd", Some(n), Some(d))
            if d > 0 && d <= 1_000_000 && n >= d && n <= 1_000_000 && n <= 240 * d =>
        {
            Some(Rate {
                n: n.into(),
                d: d.into(),
            })
        }
        ("subviewer2", None, None) => None,
        _ => return Err("microdvd requires explicit rational fps; subviewer2 has no fps".into()),
    };
    let encode = match (
        j.input.extension().and_then(|s| s.to_str()),
        j.output.extension().and_then(|s| s.to_str()),
    ) {
        (Some("srt"), Some("sub")) => true,
        (Some("sub"), Some("srt")) => false,
        _ => return Err("need .srt to .sub or .sub to .srt".into()),
    };
    if j.output.try_exists().unwrap_or(true) {
        return Err("need new output".into());
    }
    let raw = util::read_capped_text(&j.input, subs::MAX_FILE_BYTES)?;
    let (s, rows, loss) = if encode {
        let src = subs::parse(&raw, Format::Srt)?;
        if !src.warnings.is_empty() {
            return Err(BAD.into());
        }
        check(&src.cues)?;
        let mut s = String::from(if r.is_some() { "" } else { HEADER });
        for c in &src.cues {
            if let Some(f) = r {
                s.push_str(&format!(
                    "{{{}}}{{{}}}{}\n",
                    f.frame(c.start_ms),
                    f.frame(c.end_ms),
                    c.text.replace('\n', "|")
                ))
            } else {
                s.push_str(&format!(
                    "{},{}\n{}\n\n",
                    clock(c.start_ms),
                    clock(c.end_ms),
                    c.text.replace('\n', "[br]")
                ))
            }
        }
        let back = parse(&s, r)?;
        if back.len() != src.cues.len() {
            return Err(BAD.into());
        }
        let mut loss = 0;
        for (a, b) in src.cues.iter().zip(back) {
            if a.text != b.text {
                return Err("legacy conversion would alter text".into());
            }
            loss = loss
                .max((a.start_ms - b.start_ms).abs())
                .max((a.end_ms - b.end_ms).abs());
        }
        (s, src.cues.len(), loss)
    } else {
        let sub = subs::Subtitle {
            format: Format::Srt,
            cues: parse(&raw, r)?,
            ass_info: vec![],
            ass_styles: vec![],
            warnings: vec![],
        };
        let s = subs::to_srt(&sub);
        if subs::parse(&s, Format::Srt)?.cues != sub.cues {
            return Err(BAD.into());
        }
        (s, sub.cues.len(), 0)
    };
    if s.len() as u64 > subs::MAX_FILE_BYTES {
        return Err("output too large".into());
    }
    timeline::publish(&j.output, &s)?;
    Ok(
        json!({"format":j.format,"to_srt":!encode,"cue_count":rows,"export_roundtrip_max_ms":if encode{Some(loss)}else{None},"preserves_metadata":false}),
    )
}
