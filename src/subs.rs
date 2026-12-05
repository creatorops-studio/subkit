//! Subtitle model + parsers/serializers for SRT, WebVTT and ASS/SSA.
//!
//! Everything is plain text: no video, no audio, no codecs, no network.
//! A subtitle file is a list of cues (start, end, text) plus, for ASS,
//! the style/script-info lines kept verbatim so a round-trip preserves
//! the file's look.
//!
//! Hard limits (fail-closed, before any byte is trusted):
//! - input file: 20 MiB (`MAX_FILE_BYTES`)
//! - cues per file: 100,000 (`MAX_CUES`)
//! - text lines per cue: 8 (`MAX_LINES_PER_CUE`)
//! - characters per cue (visible text): 2,000 (`MAX_CUE_CHARS`)
//! - ASS nesting depth of override braces: 16 (`MAX_BRACE_DEPTH`)
//!
//! Timestamps are integer milliseconds. SRT uses `HH:MM:SS,mmm`,
//! VTT uses `HH:MM:SS.mmm` or `MM:SS.mmm`, ASS uses `H:MM:SS.cc`
//! (centiseconds). Parsers are lenient about the millisecond separator
//! (`,` or `.`) and about CRLF/BOM, strict about everything else.

use crate::util::snippet;
use serde::Serialize;

/// Milliseconds since the start of the media.
pub type Ms = i64;

/// One subtitle cue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cue {
    /// 1-based cue number in the file (SRT index / order of appearance).
    pub index: usize,
    /// Start time, milliseconds.
    pub start_ms: Ms,
    /// End time, milliseconds.
    pub end_ms: Ms,
    /// ASS style name, if the cue came from ASS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Cue text, lines joined with `\n`. For ASS this is the visible
    /// text with override tags (`{...}`) stripped and `\N` turned
    /// into `\n`; the raw text is kept in `raw_text`.
    pub text: String,
    /// Raw text as it appeared in the file (ASS only; `None` otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
}

impl Cue {
    pub fn duration_ms(&self) -> Ms {
        self.end_ms - self.start_ms
    }

    /// Visible characters for reading-speed (CPS) measurement:
    /// markup tags stripped, newlines excluded (a reader has to scan
    /// the spaces, so they count).
    pub fn visible_chars(&self) -> usize {
        strip_markup(&self.text)
            .chars()
            .filter(|c| *c != '\n')
            .count()
    }

    /// Characters per second, `None` for zero/negative duration.
    pub fn cps(&self) -> Option<f64> {
        let d = self.duration_ms();
        if d <= 0 {
            None
        } else {
            Some(self.visible_chars() as f64 / (d as f64 / 1000.0))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Format {
    Srt,
    Vtt,
    Ass,
}

impl Format {
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "srt" => Some(Format::Srt),
            "vtt" => Some(Format::Vtt),
            "ass" | "ssa" => Some(Format::Ass),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Srt => "srt",
            Format::Vtt => "vtt",
            Format::Ass => "ass",
        }
    }
}

/// A parsed subtitle file.
#[derive(Debug, Clone, Serialize)]
pub struct Subtitle {
    pub format: Format,
    pub cues: Vec<Cue>,
    /// ASS `[Script Info]` lines, kept verbatim (ASS only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ass_info: Vec<String>,
    /// ASS `[V4+ Styles]` (or `[V4 Styles]`) lines, kept verbatim.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ass_styles: Vec<String>,
    /// Non-fatal oddities found while parsing (duplicate index,
    /// unknown section, ...). The file still parsed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_CUES: usize = 100_000;
pub const MAX_LINES_PER_CUE: usize = 8;
pub const MAX_CUE_CHARS: usize = 2_000;
pub const MAX_BRACE_DEPTH: usize = 16;

fn parse_time_srt(s: &str) -> Option<Ms> {
    // HH:MM:SS,mmm or HH:MM:SS.mmm
    let mut parts = s.split(':');
    let h: i64 = parts.next()?.trim().parse().ok()?;
    let m: i64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let (sec_s, ms_s) = rest.split_once([',', '.'])?;
    let sec: i64 = sec_s.parse().ok()?;
    if ms_s.len() != 3 || !ms_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms: i64 = ms_s.parse().ok()?;
    if !(0..60).contains(&m) || !(0..60).contains(&sec) || h < 0 {
        return None;
    }
    // Checked arithmetic: absurd hours (e.g. 10^14) would overflow
    // i64 in `((h*60+m)*60+sec)*1000` — reject instead of wrapping.
    let total = h
        .checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec)?
        .checked_mul(1000)?
        .checked_add(ms)?;
    Some(total)
}

fn parse_time_vtt(s: &str) -> Option<Ms> {
    // HH:MM:SS.mmm or MM:SS.mmm
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, rest) = match parts.len() {
        2 => (0i64, parts[0].trim().parse::<i64>().ok()?, parts[1]),
        3 => (
            parts[0].trim().parse::<i64>().ok()?,
            parts[1].trim().parse::<i64>().ok()?,
            parts[2],
        ),
        _ => return None,
    };
    let rest = rest.trim();
    let (sec_s, ms_s) = rest.split_once('.')?;
    let sec: i64 = sec_s.parse().ok()?;
    if ms_s.len() != 3 || !ms_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms: i64 = ms_s.parse().ok()?;
    if !(0..60).contains(&m) || !(0..60).contains(&sec) || h < 0 {
        return None;
    }
    // Checked arithmetic: absurd hours would overflow i64 — reject.
    let total = h
        .checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec)?
        .checked_mul(1000)?
        .checked_add(ms)?;
    Some(total)
}

fn parse_time_ass(s: &str) -> Option<Ms> {
    // H:MM:SS.cc (centiseconds, 2 digits)
    let mut parts = s.split(':');
    let h: i64 = parts.next()?.trim().parse().ok()?;
    let m: i64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let (sec_s, cs_s) = rest.split_once('.')?;
    let sec: i64 = sec_s.parse().ok()?;
    if cs_s.len() != 2 || !cs_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let cs: i64 = cs_s.parse().ok()?;
    if !(0..60).contains(&m) || !(0..60).contains(&sec) || h < 0 {
        return None;
    }
    // Checked arithmetic: absurd hours would overflow i64 — reject.
    let total = h
        .checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec)?
        .checked_mul(1000)?
        .checked_add(cs * 10)?;
    Some(total)
}

fn fmt_srt(t: Ms) -> String {
    let t = t.max(0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        t / 3_600_000,
        (t / 60_000) % 60,
        (t / 1_000) % 60,
        t % 1_000
    )
}

fn fmt_vtt(t: Ms) -> String {
    let t = t.max(0);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t / 3_600_000,
        (t / 60_000) % 60,
        (t / 1_000) % 60,
        t % 1_000
    )
}

fn fmt_ass(t: Ms) -> String {
    let t = t.max(0);
    format!(
        "{}:{:02}:{:02}.{:02}",
        t / 3_600_000,
        (t / 60_000) % 60,
        (t / 1_000) % 60,
        (t % 1_000) / 10
    )
}

/// Strip `<...>` markup tags (SRT/VTT `<b>`, `<i>`, `<font ...>`).
/// Used for measurement only; the cue text itself is untouched.
pub fn strip_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Strip ASS override tags `{...}` and turn `\N` / `\n` into real
/// newlines. Returns `(visible_text, unbalanced_brace)`.
pub fn strip_ass_tags(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut unbalanced = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                depth += 1;
                if depth > MAX_BRACE_DEPTH {
                    unbalanced = true;
                }
            }
            '}' => {
                if depth == 0 {
                    unbalanced = true;
                } else {
                    depth -= 1;
                }
            }
            '\\' => {
                if depth == 0 {
                    match chars.peek() {
                        // `\\` is a literal backslash in ASS (libass
                        // treats it the same way); decode it BEFORE
                        // `\N`, so a literal `\N` in the source text
                        // (`\\N` in ASS) comes back as text, not as a
                        // line break. This is what makes SRT -> ASS
                        // -> SRT round-trip a literal `\N`.
                        Some('\\') => {
                            chars.next();
                            out.push('\\');
                        }
                        Some('N') | Some('n') => {
                            chars.next();
                            out.push('\n');
                        }
                        Some('h') => {
                            chars.next();
                            out.push(' ');
                        }
                        _ => out.push(c),
                    }
                }
            }
            _ => {
                if depth == 0 {
                    out.push(c);
                }
            }
        }
    }
    if depth != 0 {
        unbalanced = true;
    }
    (out, unbalanced)
}

fn normalize_lines(input: &str) -> Vec<String> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    input
        .lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

fn check_cue_caps(cues: &[Cue]) -> Result<(), String> {
    if cues.len() > MAX_CUES {
        return Err(format!("too many cues: {} (max {MAX_CUES})", cues.len()));
    }
    for cue in cues {
        let lines = cue.text.split('\n').count();
        if lines > MAX_LINES_PER_CUE {
            return Err(format!(
                "cue {} has {lines} lines (max {MAX_LINES_PER_CUE})",
                cue.index
            ));
        }
        if cue.text.chars().count() > MAX_CUE_CHARS {
            return Err(format!(
                "cue {} has more than {MAX_CUE_CHARS} characters",
                cue.index
            ));
        }
    }
    Ok(())
}

fn parse_srt(text: &str) -> Result<Subtitle, String> {
    let lines = normalize_lines(text);
    let mut cues: Vec<Cue> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut seen_index: std::collections::HashSet<usize> = std::collections::HashSet::new();
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        // Optional numeric index line.
        let mut index: Option<usize> = None;
        if let Ok(n) = lines[i].trim().parse::<usize>() {
            index = Some(n);
            i += 1;
            if i >= lines.len() {
                return Err(format!("cue {n}: missing timing line at end of file"));
            }
        }
        let timing = lines[i].trim().to_string();
        let Some((start_s, end_s)) = timing.split_once("-->") else {
            return Err(format!(
                "line {}: expected a timing line (\"START --> END\"), got {}",
                i + 1,
                snippet(&timing)
            ));
        };
        let start = parse_time_srt(start_s.trim())
            .ok_or_else(|| format!("line {}: bad start time {}", i + 1, snippet(start_s.trim())))?;
        let end = parse_time_srt(end_s.trim())
            .ok_or_else(|| format!("line {}: bad end time {}", i + 1, snippet(end_s.trim())))?;
        i += 1;
        let mut text_lines: Vec<String> = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            text_lines.push(lines[i].clone());
            i += 1;
        }
        if text_lines.is_empty() {
            return Err(format!(
                "cue {}: missing text (line {})",
                index.unwrap_or(cues.len() + 1),
                i + 1
            ));
        }
        let n = index.unwrap_or(cues.len() + 1);
        if !seen_index.insert(n) {
            warnings.push(format!("duplicate cue index {n} (line {})", i + 1));
        }
        cues.push(Cue {
            index: n,
            start_ms: start,
            end_ms: end,
            style: None,
            text: text_lines.join("\n"),
            raw_text: None,
        });
        if cues.len() > MAX_CUES {
            return Err(format!("too many cues (max {MAX_CUES})"));
        }
    }
    if cues.is_empty() {
        return Err("no cues found in SRT file".to_string());
    }
    check_cue_caps(&cues)?;
    Ok(Subtitle {
        format: Format::Srt,
        cues,
        ass_info: Vec::new(),
        ass_styles: Vec::new(),
        warnings,
    })
}

fn parse_vtt(text: &str) -> Result<Subtitle, String> {
    let lines = normalize_lines(text);
    let mut cues: Vec<Cue> = Vec::new();
    let warnings: Vec<String> = Vec::new();
    let mut i = 0usize;
    // Header: first non-empty line should start with WEBVTT.
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if i >= lines.len() || !lines[i].trim_start().starts_with("WEBVTT") {
        return Err("not a WebVTT file: first line must start with WEBVTT".to_string());
    }
    i += 1;
    // Skip the header block (until the first blank line).
    while i < lines.len() && !lines[i].trim().is_empty() {
        i += 1;
    }
    let mut index = 0usize;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        // NOTE / STYLE / REGION blocks are skipped wholesale.
        let head = lines[i].trim();
        if head == "NOTE"
            || head.starts_with("NOTE ")
            || head.starts_with("NOTE\t")
            || head == "STYLE"
            || head == "REGION"
        {
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                i += 1;
            }
            continue;
        }
        // Optional cue identifier line (anything that is not a timing line).
        let mut timing_line = lines[i].clone();
        if !timing_line.contains("-->") {
            i += 1;
            if i >= lines.len() {
                return Err(format!(
                    "cue id {}: missing timing line at end of file",
                    snippet(timing_line.trim())
                ));
            }
            timing_line = lines[i].clone();
        }
        if !timing_line.contains("-->") {
            return Err(format!(
                "line {}: expected a timing line (\"START --> END\"), got {}",
                i + 1,
                snippet(timing_line.trim())
            ));
        }
        let Some((start_s, rest)) = timing_line.split_once("-->") else {
            return Err(format!("line {}: bad timing line", i + 1));
        };
        // The end time may be followed by cue settings (" line:90%").
        let end_s = rest.trim().split_whitespace().next().unwrap_or("");
        let start = parse_time_vtt(start_s.trim())
            .ok_or_else(|| format!("line {}: bad start time {}", i + 1, snippet(start_s.trim())))?;
        let end = parse_time_vtt(end_s)
            .ok_or_else(|| format!("line {}: bad end time {}", i + 1, snippet(end_s)))?;
        i += 1;
        let mut text_lines: Vec<String> = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            text_lines.push(lines[i].clone());
            i += 1;
        }
        if text_lines.is_empty() {
            return Err(format!("cue {}: missing text (line {})", index + 1, i + 1));
        }
        index += 1;
        cues.push(Cue {
            index,
            start_ms: start,
            end_ms: end,
            style: None,
            text: text_lines.join("\n"),
            raw_text: None,
        });
        if cues.len() > MAX_CUES {
            return Err(format!("too many cues (max {MAX_CUES})"));
        }
    }
    if cues.is_empty() {
        return Err("no cues found in WebVTT file".to_string());
    }
    check_cue_caps(&cues)?;
    Ok(Subtitle {
        format: Format::Vtt,
        cues,
        ass_info: Vec::new(),
        ass_styles: Vec::new(),
        warnings,
    })
}

fn parse_ass(text: &str) -> Result<Subtitle, String> {
    let lines = normalize_lines(text);
    let mut cues: Vec<Cue> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut info: Vec<String> = Vec::new();
    let mut styles: Vec<String> = Vec::new();
    let mut section = String::new();
    // Column positions from the Format: line in [Events].
    // Default order: Layer, Start, End, Style, Name, MarginL,
    // MarginR, MarginV, Effect, Text.
    let mut cols: Vec<String> = vec![
        "Layer".into(),
        "Start".into(),
        "End".into(),
        "Style".into(),
        "Name".into(),
        "MarginL".into(),
        "MarginR".into(),
        "MarginV".into(),
        "Effect".into(),
        "Text".into(),
    ];
    let mut index = 0usize;
    for (ln, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_ascii_lowercase();
            continue;
        }
        match section.as_str() {
            "[script info]" => info.push(raw.clone()),
            "[v4+ styles]" | "[v4 styles]" => styles.push(raw.clone()),
            "[events]" => {
                // ASS keywords are case-insensitive; match on the
                // lowercased line but slice the rest from the
                // original (same byte offsets — the prefixes are ASCII).
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("format:") {
                    let rest = &line["format:".len()..];
                    cols = rest
                        .split(',')
                        .map(|c| c.trim().to_ascii_lowercase())
                        .collect();
                    if !cols.contains(&"start".to_string())
                        || !cols.contains(&"end".to_string())
                        || !cols.contains(&"text".to_string())
                    {
                        return Err(format!(
                            "line {}: [Events] Format: line must include Start, End and Text",
                            ln + 1
                        ));
                    }
                    // Dialogue lines are split on commas before Text,
                    // so Text must be the last column — otherwise a
                    // comma inside the text is indistinguishable from
                    // a field separator and the line mis-parses. (ASS
                    // files in the wild put Text last; anything else
                    // is refused with this error instead of silently
                    // producing wrong cues.)
                    if cols.last().map(|c| c.as_str()) != Some("text") {
                        return Err(format!(
                            "line {}: [Events] Format: Text must be the last column",
                            ln + 1
                        ));
                    }
                } else if lower.starts_with("dialogue:") {
                    let rest = &line["dialogue:".len()..];
                    // Split into exactly cols.len() fields; Text is last
                    // and may contain commas.
                    let mut fields: Vec<&str> = Vec::new();
                    let mut rest_s = rest.trim_start();
                    for _ in 0..cols.len().saturating_sub(1) {
                        match rest_s.split_once(',') {
                            Some((f, r)) => {
                                fields.push(f.trim());
                                rest_s = r;
                            }
                            None => {
                                fields.push(rest_s.trim());
                                rest_s = "";
                                break;
                            }
                        }
                    }
                    fields.push(rest_s);
                    let get = |name: &str| -> Option<&str> {
                        cols.iter()
                            .position(|c| c == name)
                            .and_then(|p| fields.get(p).copied())
                    };
                    let Some(start_s) = get("start") else {
                        return Err(format!("line {}: Dialogue without Start", ln + 1));
                    };
                    let Some(end_s) = get("end") else {
                        return Err(format!("line {}: Dialogue without End", ln + 1));
                    };
                    let Some(text_s) = get("text") else {
                        return Err(format!("line {}: Dialogue without Text", ln + 1));
                    };
                    let start = parse_time_ass(start_s).ok_or_else(|| {
                        format!("line {}: bad Start time {}", ln + 1, snippet(start_s))
                    })?;
                    let end = parse_time_ass(end_s).ok_or_else(|| {
                        format!("line {}: bad End time {}", ln + 1, snippet(end_s))
                    })?;
                    let (visible, unbalanced) = strip_ass_tags(text_s);
                    if unbalanced {
                        warnings.push(format!(
                            "cue {}: unbalanced {{...}} override braces (line {})",
                            index + 1,
                            ln + 1
                        ));
                    }
                    index += 1;
                    cues.push(Cue {
                        index,
                        start_ms: start,
                        end_ms: end,
                        style: get("style").map(|s| s.to_string()),
                        text: visible,
                        raw_text: Some(text_s.to_string()),
                    });
                    if cues.len() > MAX_CUES {
                        return Err(format!("too many cues (max {MAX_CUES})"));
                    }
                } else if lower.starts_with("comment:") {
                    // Comments are not cues; ignore.
                } else {
                    warnings.push(format!("line {}: unknown [Events] line ignored", ln + 1));
                }
            }
            _ => {}
        }
    }
    if cues.is_empty() {
        return Err("no Dialogue lines found in ASS file".to_string());
    }
    check_cue_caps(&cues)?;
    Ok(Subtitle {
        format: Format::Ass,
        cues,
        ass_info: info,
        ass_styles: styles,
        warnings,
    })
}

/// Parse subtitle text in the given format.
pub fn parse(text: &str, format: Format) -> Result<Subtitle, String> {
    match format {
        Format::Srt => parse_srt(text),
        Format::Vtt => parse_vtt(text),
        Format::Ass => parse_ass(text),
    }
}

/// Serialize to SRT. Blocks are joined with a blank line; the file
/// ends with a single newline (no trailing blank line).
pub fn to_srt(sub: &Subtitle) -> String {
    let blocks: Vec<String> = sub
        .cues
        .iter()
        .enumerate()
        .map(|(i, cue)| {
            format!(
                "{}\n{} --> {}\n{}",
                i + 1,
                fmt_srt(cue.start_ms),
                fmt_srt(cue.end_ms),
                cue.text
            )
        })
        .collect();
    let mut out = blocks.join("\n\n");
    out.push('\n');
    out
}

/// Serialize to WebVTT.
pub fn to_vtt(sub: &Subtitle) -> String {
    let blocks: Vec<String> = sub
        .cues
        .iter()
        .map(|cue| {
            format!(
                "{} --> {}\n{}",
                fmt_vtt(cue.start_ms),
                fmt_vtt(cue.end_ms),
                cue.text
            )
        })
        .collect();
    let mut out = String::from("WEBVTT\n\n");
    out.push_str(&blocks.join("\n\n"));
    out.push('\n');
    out
}

/// Serialize to ASS. Style/script-info lines are kept verbatim when
/// the file came from ASS; otherwise a minimal Default style is used.
/// Cue text is written with `\N` line breaks and the original raw
/// text is used when it survives (override tags intact).
pub fn to_ass(sub: &Subtitle) -> String {
    let mut out = String::new();
    if sub.ass_info.is_empty() {
        out.push_str("[Script Info]\nTitle: subkit export\nScriptType: v4.00+\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n");
    } else {
        out.push_str("[Script Info]\n");
        for l in &sub.ass_info {
            out.push_str(l);
            out.push('\n');
        }
        out.push('\n');
    }
    if sub.ass_styles.is_empty() {
        out.push_str("[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n");
    } else {
        out.push_str("[V4+ Styles]\n");
        for l in &sub.ass_styles {
            if l.trim_start().to_ascii_lowercase().starts_with("format:") {
                continue;
            }
            out.push_str(l);
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    for cue in &sub.cues {
        let style = cue.style.clone().unwrap_or_else(|| "Default".to_string());
        // A literal backslash in the text must be escaped as `\\`,
        // otherwise a literal `\N` in the source would be re-read as
        // a line break on the next parse (audit Low finding). The
        // original raw ASS text is already escaped, so it is kept
        // verbatim; only the rebuilt-from-visible-text path escapes.
        let text = match &cue.raw_text {
            Some(raw) => raw.clone(),
            None => cue.text.replace('\\', "\\\\").replace('\n', "\\N"),
        };
        out.push_str(&format!(
            "Dialogue: 0,{},{},{},,0,0,0,,{}\n",
            fmt_ass(cue.start_ms),
            fmt_ass(cue.end_ms),
            style,
            text
        ));
    }
    out
}

/// Serialize in the given format.
pub fn serialize(sub: &Subtitle, format: Format) -> String {
    match format {
        Format::Srt => to_srt(sub),
        Format::Vtt => to_vtt(sub),
        Format::Ass => to_ass(sub),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\n00:00:01,000 --> 00:00:04,000\nHello world.\n\n2\n00:00:05,000 --> 00:00:07,500\nSecond line\nwith two lines.\n";
    const VTT: &str = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nHello world.\n\n00:00:05.000 --> 00:00:07.500\nSecond line\n";
    const ASS: &str = "[Script Info]\nTitle: Test\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,Hello {\\b1}world{\\b0}.\nDialogue: 0,0:00:05.00,0:00:07.50,Default,,0,0,0,,Second\\Nline\n";

    #[test]
    fn srt_parses() {
        let sub = parse(SRT, Format::Srt).unwrap();
        assert_eq!(sub.cues.len(), 2);
        assert_eq!(sub.cues[0].start_ms, 1000);
        assert_eq!(sub.cues[0].end_ms, 4000);
        assert_eq!(sub.cues[0].text, "Hello world.");
        assert_eq!(sub.cues[1].text, "Second line\nwith two lines.");
    }

    #[test]
    fn srt_round_trips() {
        let sub = parse(SRT, Format::Srt).unwrap();
        assert_eq!(to_srt(&sub), SRT);
    }

    #[test]
    fn vtt_parses_and_round_trips() {
        let sub = parse(VTT, Format::Vtt).unwrap();
        assert_eq!(sub.cues.len(), 2);
        assert_eq!(sub.cues[1].end_ms, 7500);
        assert_eq!(to_vtt(&sub), VTT);
    }

    #[test]
    fn vtt_mm_ss_timestamps() {
        let sub = parse("WEBVTT\n\n01:01.500 --> 01:04.000\nHi.\n", Format::Vtt).unwrap();
        assert_eq!(sub.cues[0].start_ms, 61_500);
    }

    #[test]
    fn vtt_rejects_missing_header() {
        assert!(parse("00:00:01.000 --> 00:00:04.000\nHi.\n", Format::Vtt).is_err());
    }

    #[test]
    fn vtt_skips_note_and_style_blocks() {
        let sub = parse(
            "WEBVTT - test\nKind: captions\n\nNOTE\nthis is a comment\n\nSTYLE\n::cue { color: lime }\n\n00:00:01.000 --> 00:00:02.000\nHi.\n",
            Format::Vtt,
        )
        .unwrap();
        assert_eq!(sub.cues.len(), 1);
    }

    #[test]
    fn ass_parses_and_strips_tags() {
        let sub = parse(ASS, Format::Ass).unwrap();
        assert_eq!(sub.cues.len(), 2);
        assert_eq!(sub.cues[0].text, "Hello world.");
        assert_eq!(sub.cues[0].style.as_deref(), Some("Default"));
        assert_eq!(sub.cues[1].text, "Second\nline");
        assert_eq!(sub.cues[1].raw_text.as_deref(), Some("Second\\Nline"));
    }

    #[test]
    fn ass_round_trips_dialogue_times() {
        let sub = parse(ASS, Format::Ass).unwrap();
        let out = to_ass(&sub);
        let sub2 = parse(&out, Format::Ass).unwrap();
        assert_eq!(sub2.cues.len(), 2);
        assert_eq!(sub2.cues[0].start_ms, 1000);
        assert_eq!(sub2.cues[0].end_ms, 4000);
        assert_eq!(sub2.cues[0].text, "Hello world.");
    }

    #[test]
    fn srt_rejects_bad_timing() {
        assert!(parse("1\n00:00:01 --> 00:00:04,000\nHi.\n", Format::Srt).is_err());
        // 60 minutes is invalid; 25 hours is valid (long videos).
        assert!(parse("1\n00:60:01,000 --> 00:00:04,000\nHi.\n", Format::Srt).is_err());
        assert!(parse("1\n25:00:01,000 --> 25:00:04,000\nHi.\n", Format::Srt).is_ok());
    }

    #[test]
    fn srt_rejects_absurd_hours_that_would_overflow() {
        // Regression (manual review): ((h*60+m)*60+sec)*1000 overflows
        // i64 for h ≈ 10^14 — plain arithmetic wrapped in release
        // builds. Absurd hours must be rejected, not wrapped.
        assert!(
            parse(
                "1\n100000000000000:00:01,000 --> 100000000000000:00:04,000\nHi.\n",
                Format::Srt
            )
            .is_err()
        );
        assert!(
            parse(
                "1\n999999999:00:01,000 --> 999999999:00:04,000\nHi.\n",
                Format::Srt
            )
            .is_ok()
        );
    }

    #[test]
    fn srt_tolerates_missing_index_and_dot_separator() {
        let sub = parse("00:00:01.000 --> 00:00:04.000\nHi.\n", Format::Srt).unwrap();
        assert_eq!(sub.cues.len(), 1);
        assert_eq!(sub.cues[0].index, 1);
    }

    #[test]
    fn ass_accepts_lowercase_keywords() {
        // Regression (audit Low): ASS keywords are case-insensitive;
        // lowercase format:/dialogue: lines were silently ignored.
        let ass = "[events]\nformat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\ndialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,Hi.\n";
        let sub = parse(ass, Format::Ass).unwrap();
        assert_eq!(sub.cues.len(), 1);
        assert_eq!(sub.cues[0].text, "Hi.");
    }

    #[test]
    fn ass_rejects_text_not_last_in_format() {
        // Regression (audit Low): Text anywhere but last makes commas
        // in the text indistinguishable from field separators.
        let ass = "[Events]\nFormat: Text, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect\nDialogue: Hello, world,0:00:01.00,0:00:04.00,Default,,0,0,0,\n";
        let err = parse(ass, Format::Ass).expect_err("Text not last must be refused");
        assert!(err.contains("Text must be the last column"), "{err}");
    }

    #[test]
    fn literal_backslash_n_round_trips_through_ass() {
        // Regression (audit Low): a literal `\N` in SRT text became
        // a real line break after SRT -> ASS -> SRT.
        let srt = "1\n00:00:01,000 --> 00:00:04,000\nLine one\\NLine two\n";
        let sub = parse(srt, Format::Srt).unwrap();
        assert_eq!(sub.cues[0].text, "Line one\\NLine two");
        let ass = serialize(&sub, Format::Ass);
        assert!(ass.contains("Line one\\\\NLine two"), "{ass}");
        let back = parse(&ass, Format::Ass).unwrap();
        assert_eq!(back.cues[0].text, "Line one\\NLine two");
        // And a real multi-line cue still uses \N and comes back.
        let srt2 = "1\n00:00:01,000 --> 00:00:04,000\nFirst\nSecond\n";
        let sub2 = parse(srt2, Format::Srt).unwrap();
        let ass2 = serialize(&sub2, Format::Ass);
        assert!(ass2.contains("First\\NSecond"), "{ass2}");
        let back2 = parse(&ass2, Format::Ass).unwrap();
        assert_eq!(back2.cues[0].text, "First\nSecond");
    }

    #[test]
    fn parser_error_does_not_echo_a_5mb_line() {
        // Regression (audit M4): one 5 MB line used to echo back as
        // 5 MB of stderr.
        let bad = format!(
            "1\n00:00:01,000 --> 00:00:04,000\n{}\n",
            "x".repeat(5_000_000)
        );
        let err = parse(&bad, Format::Srt).expect_err("over-long cue must fail caps");
        assert!(err.len() < 1000, "error is {} bytes", err.len());
        let bad_line = format!("{}\n", "y".repeat(5000));
        let err2 = parse(&bad_line, Format::Srt).expect_err("bad line must fail");
        assert!(err2.len() < 500, "error is {} bytes", err2.len());
        assert!(err2.contains("truncated"), "{err2}");
    }

    #[test]
    fn strip_markup_removes_tags() {
        assert_eq!(strip_markup("<b>bold</b> and <i>x</i>"), "bold and x");
        assert_eq!(strip_markup("plain"), "plain");
    }

    #[test]
    fn strip_ass_tags_handles_braces() {
        let (t, unbal) = strip_ass_tags("{\\pos(10,20)}Hi{\\b1} there");
        assert_eq!(t, "Hi there");
        assert!(!unbal);
        let (_, unbal) = strip_ass_tags("oops {\\b1 no close");
        assert!(unbal);
    }

    #[test]
    fn cue_caps_reject_huge_cue() {
        let mut sub = parse(SRT, Format::Srt).unwrap();
        sub.cues[0].text = "x".repeat(MAX_CUE_CHARS + 1);
        assert!(check_cue_caps(&sub.cues).is_err());
    }

    #[test]
    fn time_formatting() {
        assert_eq!(fmt_srt(3_661_234), "01:01:01,234");
        assert_eq!(fmt_vtt(61_500), "00:01:01.500");
        assert_eq!(fmt_ass(61_540), "0:01:01.54");
    }
}
