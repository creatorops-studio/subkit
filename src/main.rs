//! subkit — Free Open-Source Subtitle Timing & QC CLI for AI Agents.
//!
//! Check, retime and convert SRT/VTT/ASS subtitles in one command —
//! overlaps, reading speed, bad timing as machine-readable JSON, with
//! an MCP server for Claude Code, Cursor, and Codex. Offline, except
//! for the future Pro license check (not in this free build).
//!
//! Subtitle work only: no video, no audio, no codecs, no network.

mod bench;
mod fix;
mod layout;
mod legacy;
mod mcp;
mod parts;
mod qc;
mod retime;
mod subs;
mod timeline;
mod util;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "subkit",
    version,
    about = "Free open-source subtitle timing & QC CLI for AI agents — check, retime and convert SRT/VTT/ASS subtitles in one command, offline, in Rust. MCP server included.",
    long_about = "subkit checks, retimes and converts SRT/VTT/ASS subtitles — overlap detection, reading-speed (CPS) check, min/max duration, gap check, line-length check, shift/scale timing, format conversion, batch mode — headless, offline, no cloud, no API key.\n\nFree core: SRT/VTT/ASS parse + validate + convert, overlap/CPS/duration/gap/line-length checks with machine-readable JSON, shift/scale timing, automatic safe fixes (trim overlaps, enforce gaps, extend short cues), batch mode, and an MCP server (stdio, 4 tools).\n\nNot implemented in this CLI: karaoke styling, burn-in rendering, ASR transcription or hosted batch API."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Apply a selected-range SRT nudge, same-text or same-time merge from JSON. Omit output for preview.
    Timeline { job: PathBuf },
    /// Convert plain UTF-8 SRT to or from MicroDVD or SubViewer 2 .sub using a JSON job.
    Legacy { job: PathBuf },
    /// Preview or execute an SRT file split or join from a JSON job.
    Parts { job: PathBuf },
    /// Inspect or repair SRT line breaks and reading speed under a JSON policy.
    Readability { job: PathBuf },
    /// Run subtitle QC: overlaps, reading speed (CPS), too-short /
    /// too-long cues, gaps under 2 frames, line length, line count,
    /// empty cues, out-of-order cues. Machine-readable with --json.
    /// Exits 1 when any error-level issue is found.
    Check {
        /// Subtitle file (.srt, .vtt, .ass, .ssa).
        input: PathBuf,
        /// Print machine-readable JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Shift every cue by an offset in milliseconds (may be negative).
    /// Refuses to produce a cue that starts before 0.
    Shift {
        /// Subtitle file.
        input: PathBuf,
        /// Output file (must differ from input).
        #[arg(long, short)]
        output: PathBuf,
        /// Offset in milliseconds.
        #[arg(long, allow_negative_numbers = true)]
        ms: i64,
        /// Output format: srt, vtt or ass (default: same as input).
        #[arg(long)]
        format: Option<String>,
    },
    /// Scale timing by a factor around an anchor (default 0 ms).
    /// Factor must be a finite number > 0.
    Scale {
        /// Subtitle file.
        input: PathBuf,
        /// Output file (must differ from input).
        #[arg(long, short)]
        output: PathBuf,
        /// Scale factor (e.g. 1.04 for 25fps -> 24fps).
        #[arg(long, allow_negative_numbers = true)]
        factor: f64,
        /// Anchor time in milliseconds (default 0).
        #[arg(long)]
        anchor_ms: Option<i64>,
        /// Output format: srt, vtt or ass (default: same as input).
        #[arg(long)]
        format: Option<String>,
    },
    /// Convert a subtitle file between SRT, WebVTT and ASS/SSA
    /// without changing timing.
    Convert {
        /// Subtitle file.
        input: PathBuf,
        /// Output file (must differ from input).
        #[arg(long, short)]
        output: PathBuf,
        /// Output format: srt, vtt or ass.
        #[arg(long)]
        format: String,
    },
    /// Apply the safe automatic repairs from a fix-spec JSON file:
    /// trim overlaps, enforce a minimum gap, extend short cues.
    /// Line length, CPS and text are never auto-edited.
    Fix {
        /// Fix-spec JSON file (see examples/fix.json).
        spec: PathBuf,
        /// Print the fix report as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Run many fix jobs at once from a batch JSON file
    /// ({"jobs": [fix-spec, ...]}). One bad job does not stop the others.
    Batch {
        /// Batch JSON file (see examples/batch.json).
        batch: PathBuf,
        /// Print the batch report as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Start the MCP server on stdio (for Claude Code, Cursor, Codex).
    Mcp,
    /// Measure parse/QC/convert timings, peak RSS, binary size and
    /// the token saving of a fix-spec JSON vs the agent hand-rewriting
    /// the whole subtitle file for the same job. Numbers are measured
    /// on this machine, not copied from marketing.
    Benchmark,
}

fn main() {
    let cli = Cli::parse();
    let code = match run(cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn load_subtitle(path: &PathBuf) -> Result<(subs::Subtitle, subs::Format), String> {
    let format = subs::Format::from_path(path).ok_or_else(|| {
        format!(
            "cannot guess the format from {} (want .srt, .vtt, .ass or .ssa)",
            util::safe_display(path)
        )
    })?;
    let text = util::read_capped_text(path, subs::MAX_FILE_BYTES)?;
    let sub = subs::parse(&text, format)?;
    Ok((sub, format))
}

fn parse_out_format(want: &Option<String>, fallback: subs::Format) -> Result<subs::Format, String> {
    match want {
        None => Ok(fallback),
        Some(f) => match f.to_ascii_lowercase().as_str() {
            "srt" => Ok(subs::Format::Srt),
            "vtt" => Ok(subs::Format::Vtt),
            "ass" | "ssa" => Ok(subs::Format::Ass),
            other => Err(format!(
                "unknown format {} (want srt, vtt or ass)",
                util::snippet(other)
            )),
        },
    }
}

fn write_subtitle(
    sub: &subs::Subtitle,
    format: subs::Format,
    output: &PathBuf,
    input: &PathBuf,
) -> Result<u64, String> {
    if util::same_file(input, output) {
        return Err("output path must differ from input path".to_string());
    }
    // A transform must never silently propagate a broken file
    // (audit Low finding: inverted cues were converted/shifted
    // without complaint). `fix` has its own write path and is
    // exempt — partial repair is its contract.
    retime::validate_times(sub)?;
    let text = subs::serialize(sub, format);
    let mut file = util::open_output_file(output)?;
    use std::io::Write as _;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", util::safe_display(output)))?;
    Ok(text.len() as u64)
}

fn run(cmd: Commands) -> Result<i32, String> {
    match cmd {
        Commands::Readability { job } => {
            let value = serde_json::from_str(&util::read_capped_text(&job, 1048576)?)
                .map_err(|_| "invalid readability JSON")?;
            println!("{}", layout::run(&value)?);
            Ok(0)
        }
        Commands::Parts { job } => {
            let value = serde_json::from_str(&util::read_capped_text(&job, 1048576)?)
                .map_err(|_| "invalid parts JSON")?;
            println!("{}", parts::run(&value)?);
            Ok(0)
        }
        Commands::Legacy { job } => {
            let value = serde_json::from_str(&util::read_capped_text(&job, 1048576)?)
                .map_err(|_| "invalid legacy JSON")?;
            println!("{}", legacy::run(&value)?);
            Ok(0)
        }
        Commands::Timeline { job } => {
            let value = serde_json::from_str(&util::read_capped_text(&job, 1048576)?)
                .map_err(|_| "invalid timeline JSON")?;
            println!("{}", timeline::run(&value)?);
            Ok(0)
        }
        Commands::Check { input, json } => {
            let (sub, _) = load_subtitle(&input)?;
            let report = qc::check(&sub, &qc::QcConfig::default());
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                for i in &report.issues {
                    println!(
                        "[{}] {} cue {} — {}",
                        i.severity.label(),
                        i.code,
                        i.cue.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                        i.message
                    );
                    println!("       suggestion: {}", i.suggestion);
                }
                println!(
                    "{} cue(s): {} error(s), {} warning(s), {} info",
                    report.cue_count,
                    report.summary.errors,
                    report.summary.warnings,
                    report.summary.info
                );
            }
            Ok(if report.summary.errors > 0 { 1 } else { 0 })
        }
        Commands::Shift {
            input,
            output,
            ms,
            format,
        } => {
            let (mut sub, in_format) = load_subtitle(&input)?;
            let out_format = parse_out_format(&format, in_format)?;
            retime::shift(&mut sub, ms)?;
            let bytes = write_subtitle(&sub, out_format, &output, &input)?;
            println!(
                "wrote {} ({} cues, {} bytes, shifted {:+} ms)",
                util::safe_display(&output),
                sub.cues.len(),
                bytes,
                ms
            );
            Ok(0)
        }
        Commands::Scale {
            input,
            output,
            factor,
            anchor_ms,
            format,
        } => {
            let (mut sub, in_format) = load_subtitle(&input)?;
            let out_format = parse_out_format(&format, in_format)?;
            retime::scale(&mut sub, factor, anchor_ms.unwrap_or(0))?;
            let bytes = write_subtitle(&sub, out_format, &output, &input)?;
            println!(
                "wrote {} ({} cues, {} bytes, scaled x{factor})",
                util::safe_display(&output),
                sub.cues.len(),
                bytes
            );
            Ok(0)
        }
        Commands::Convert {
            input,
            output,
            format,
        } => {
            let (sub, in_format) = load_subtitle(&input)?;
            let out_format = parse_out_format(&Some(format), in_format)?;
            let bytes = write_subtitle(&sub, out_format, &output, &input)?;
            println!(
                "wrote {} ({} cues, {} bytes, {} -> {})",
                util::safe_display(&output),
                sub.cues.len(),
                bytes,
                in_format.name(),
                out_format.name()
            );
            Ok(0)
        }
        Commands::Fix { spec, json } => {
            let spec_path = spec.clone();
            let spec = fix::load_spec(&spec_path)?;
            if util::same_file(&spec_path, std::path::Path::new(&spec.output)) {
                return Err("output path must differ from the fix spec".to_string());
            }
            let report = fix::run_spec(&spec)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!(
                    "{} cue(s): {} -> {} error(s), {} -> {} warning(s)",
                    report.cue_count,
                    report.errors_before,
                    report.errors_after,
                    report.warnings_before,
                    report.warnings_after
                );
                for a in &report.applied {
                    println!("  fixed: {a}");
                }
                for s in &report.skipped {
                    println!("  skipped: {s}");
                }
                println!("wrote {}", util::escape_unsafe_text(&report.output));
            }
            Ok(0)
        }
        Commands::Batch { batch, json } => {
            let text = util::read_capped_text(&batch, 1024 * 1024)?;
            let doc: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("invalid batch JSON: {e}"))?;
            let jobs = doc
                .get("jobs")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "batch JSON must have a \"jobs\" array of fix specs".to_string())?;
            if jobs.len() > mcp::MAX_BATCH_FILES {
                return Err(format!(
                    "too many jobs: {} (max {})",
                    jobs.len(),
                    mcp::MAX_BATCH_FILES
                ));
            }
            let mut results: Vec<serde_json::Value> = Vec::new();
            let mut ok = 0usize;
            // Protect the batch document and all existing sources before
            // writing any job. New outputs can still feed a later job.
            let mut protected_inputs = vec![batch.clone()];
            protected_inputs.extend(
                jobs.iter()
                    .filter_map(|job| job.get("input")?.as_str())
                    .map(PathBuf::from)
                    .filter(|path| path.exists()),
            );
            // Duplicate outputs (audit M6): two jobs writing the same
            // file would silently destroy the first job's output. The
            // second job fails instead; the other jobs still run.
            let mut seen_outputs: std::collections::HashSet<std::path::PathBuf> =
                std::collections::HashSet::new();
            for job in jobs {
                let spec: retime::FixSpec = match serde_json::from_value(job.clone()) {
                    Ok(s) => s,
                    Err(e) => {
                        results.push(serde_json::json!({"ok": false, "error": format!("invalid fix spec: {e}")}));
                        continue;
                    }
                };
                let out_path = std::path::Path::new(&spec.output);
                if out_path.exists()
                    && protected_inputs
                        .iter()
                        .any(|input| util::same_file(input, out_path))
                {
                    results.push(serde_json::json!({
                        "ok": false, "input": spec.input,
                        "error": "output would overwrite a batch input or the batch document"
                    }));
                    continue;
                }
                let norm_out = util::normalize_path(out_path);
                // Only outputs that were actually written count: a
                // job that failed wrote nothing, so a later job may
                // still use the same path.
                if seen_outputs.contains(&norm_out) {
                    results.push(serde_json::json!({"ok": false, "input": spec.input, "error": format!("duplicate output path {} — already used by an earlier job in this batch", util::escape_unsafe_text(&spec.output))}));
                    continue;
                }
                match fix::run_spec(&spec) {
                    Ok(r) => {
                        seen_outputs.insert(norm_out);
                        ok += 1;
                        results.push(serde_json::json!({"ok": true, "report": r}));
                    }
                    Err(e) => {
                        results.push(
                            serde_json::json!({"ok": false, "input": spec.input, "error": e}),
                        );
                    }
                }
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({"ok": ok, "total": jobs.len(), "results": results})
                    )
                    .unwrap()
                );
            } else {
                println!("batch: {ok}/{} job(s) ok", jobs.len());
                for r in &results {
                    if r["ok"].as_bool() == Some(true) {
                        let rep = &r["report"];
                        println!(
                            "  ok: {} -> {} ({} cues, {} fix(es), {} skipped)",
                            util::escape_unsafe_text(rep["input"].as_str().unwrap_or("?")),
                            util::escape_unsafe_text(rep["output"].as_str().unwrap_or("?")),
                            rep["cue_count"].as_u64().unwrap_or(0),
                            rep["applied"].as_array().map(|a| a.len()).unwrap_or(0),
                            rep["skipped"].as_array().map(|a| a.len()).unwrap_or(0)
                        );
                    } else {
                        println!(
                            "  FAILED: {} — {}",
                            util::escape_unsafe_text(
                                r.get("input").and_then(|v| v.as_str()).unwrap_or("?")
                            ),
                            util::escape_unsafe_text(r["error"].as_str().unwrap_or("?"))
                        );
                    }
                }
            }
            Ok(if ok == jobs.len() { 0 } else { 1 })
        }
        Commands::Mcp => {
            mcp::run();
            Ok(0)
        }
        Commands::Benchmark => {
            let b = bench::run()?;
            println!("{}", serde_json::to_string_pretty(&b).unwrap());
            Ok(0)
        }
    }
}
