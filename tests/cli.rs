//! Integration tests: run the built binary end to end.

use std::path::PathBuf;
use std::process::Command;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_subkit"))
}

fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("subkit-cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples")
}

fn copy_example(dir: &PathBuf, name: &str) -> PathBuf {
    let src = examples().join(name);
    let dst = dir.join(name);
    std::fs::copy(&src, &dst).unwrap();
    dst
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn check_sample_reports_known_issues() {
    let dir = workdir("check");
    let sample = copy_example(&dir, "sample.srt");
    let (code, out, _) = run(&["check", sample.to_str().unwrap()]);
    // The sample has 1 OVERLAP error + 1 CPS error -> exit 1.
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("OVERLAP"), "{out}");
    assert!(out.contains("CPS_TOO_HIGH"), "{out}");
    assert!(out.contains("SMALL_GAP"), "{out}");
    assert!(out.contains("SHORT_DURATION"), "{out}");
    assert!(out.contains("LINE_TOO_LONG"), "{out}");
}

#[test]
fn check_json_is_machine_readable() {
    let dir = workdir("check-json");
    let sample = copy_example(&dir, "sample.srt");
    let (code, out, _) = run(&["check", "--json", sample.to_str().unwrap()]);
    assert_eq!(code, 1, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["cue_count"], 24);
    // 3 errors: OVERLAP + CPS_TOO_HIGH + LINE_TOO_LONG (all cue 5/6).
    assert_eq!(v["summary"]["errors"], 3);
    assert!(v["issues"].as_array().unwrap().len() >= 5);
}

#[test]
fn check_clean_file_exits_zero() {
    let dir = workdir("check-clean");
    let sample = copy_example(&dir, "sample-fixed.srt");
    let (code, out, _) = run(&["check", sample.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("0 error(s)"), "{out}");
}

#[test]
fn shift_writes_shifted_file() {
    let dir = workdir("shift");
    let sample = copy_example(&dir, "sample.srt");
    let out_path = dir.join("shifted.srt");
    let (code, out, _) = run(&[
        "shift",
        sample.to_str().unwrap(),
        "-o",
        out_path.to_str().unwrap(),
        "--ms",
        "1500",
    ]);
    assert_eq!(code, 0, "{out}");
    let text = std::fs::read_to_string(&out_path).unwrap();
    assert!(text.contains("00:00:02,500 --> 00:00:05,000"));
}

#[test]
fn shift_refuses_negative_start() {
    let dir = workdir("shift-neg");
    let sample = copy_example(&dir, "sample.srt");
    let out_path = dir.join("out.srt");
    let (code, _, err) = run(&[
        "shift",
        sample.to_str().unwrap(),
        "-o",
        out_path.to_str().unwrap(),
        "--ms",
        "-1500",
    ]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("before 0"), "{err}");
    assert!(!out_path.exists());
}

#[test]
fn convert_srt_to_vtt_and_back() {
    let dir = workdir("convert");
    let sample = copy_example(&dir, "sample.srt");
    let vtt = dir.join("out.vtt");
    let (code, _, err) = run(&[
        "convert",
        sample.to_str().unwrap(),
        "-o",
        vtt.to_str().unwrap(),
        "--format",
        "vtt",
    ]);
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(&vtt).unwrap();
    assert!(text.starts_with("WEBVTT"));
    assert!(text.contains("00:00:01.000 --> 00:00:03.500"));
    // And back to SRT.
    let back = dir.join("back.srt");
    let (code, _, err) = run(&[
        "convert",
        vtt.to_str().unwrap(),
        "-o",
        back.to_str().unwrap(),
        "--format",
        "srt",
    ]);
    assert_eq!(code, 0, "{err}");
    let (code, out, _) = run(&["check", back.to_str().unwrap()]);
    assert_eq!(code, 1, "{out}"); // same issues as the sample
    assert!(out.contains("OVERLAP"), "{out}");
}

#[test]
fn convert_to_ass_keeps_times() {
    let dir = workdir("convert-ass");
    let sample = copy_example(&dir, "sample.srt");
    let ass = dir.join("out.ass");
    let (code, _, err) = run(&[
        "convert",
        sample.to_str().unwrap(),
        "-o",
        ass.to_str().unwrap(),
        "--format",
        "ass",
    ]);
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(&ass).unwrap();
    assert!(text.contains("[Events]"));
    assert!(text.contains(
        "Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,Welcome back to the kitchen."
    ));
}

#[test]
fn fix_spec_removes_errors() {
    let dir = workdir("fix");
    copy_example(&dir, "sample.srt");
    let spec = dir.join("fix.json");
    std::fs::write(
        &spec,
        r#"{"input": "sample.srt", "output": "fixed.srt", "fix": {"trim_overlaps": true, "min_gap_ms": 83, "extend_short_ms": 833}}"#,
    )
    .unwrap();
    // Run from inside the workdir so relative paths resolve.
    let out = Command::new(bin())
        .args(["fix", spec.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code().unwrap(),
        0,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fixed = std::fs::read_to_string(dir.join("fixed.srt")).unwrap();
    // Cue 5 was trimmed (end 14,000 -> 13,417) then shifted +83 ms
    // with the rest of the file, so it ends at 13,500; cue 6 starts
    // at 13,666 (the gap pass adds another 83 ms because cue 6 still
    // started exactly at cue 5's end). The overlap is gone.
    assert!(fixed.contains("00:00:13,500"));
    assert!(fixed.contains("00:00:13,666"));
    // fix never rewords text, so CPS_TOO_HIGH and LINE_TOO_LONG on
    // cue 5 survive by design — but OVERLAP, SMALL_GAP and
    // SHORT_DURATION are gone.
    let (code, out, _) = run(&["check", dir.join("fixed.srt").to_str().unwrap()]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("CPS_TOO_HIGH"), "{out}");
    assert!(!out.contains("OVERLAP"), "{out}");
    assert!(!out.contains("SMALL_GAP"), "{out}");
    assert!(!out.contains("SHORT_DURATION"), "{out}");
}

#[test]
fn fix_refuses_output_over_input() {
    let dir = workdir("fix-same");
    let sample = copy_example(&dir, "sample.srt");
    let spec = dir.join("fix.json");
    std::fs::write(
        &spec,
        format!(
            r#"{{"input": {:?}, "output": {:?}}}"#,
            sample.to_string_lossy(),
            sample.to_string_lossy()
        ),
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["fix", spec.to_str().unwrap()])
        .output()
        .unwrap();
    assert_ne!(out.status.code().unwrap(), 0);
    assert!(String::from_utf8_lossy(&out.stderr).contains("must differ"));
}

#[test]
fn batch_runs_two_jobs() {
    let dir = workdir("batch");
    copy_example(&dir, "sample.srt");
    copy_example(&dir, "sample.vtt");
    let batch = dir.join("batch.json");
    std::fs::write(
        &batch,
        r#"{"jobs": [{"input": "sample.srt", "output": "fixed-srt.srt"}, {"input": "sample.vtt", "output": "fixed-vtt.vtt"}]}"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["batch", batch.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code().unwrap(),
        0,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.join("fixed-srt.srt").exists());
    assert!(dir.join("fixed-vtt.vtt").exists());
}

#[test]
fn batch_refuses_duplicate_outputs() {
    // Regression (audit M6): two jobs with the same output used to
    // both report ok while the second destroyed the first's output.
    let dir = workdir("batch-dup");
    copy_example(&dir, "sample.srt");
    copy_example(&dir, "sample.vtt");
    let batch = dir.join("batch.json");
    std::fs::write(
        &batch,
        r#"{"jobs": [{"input": "sample.srt", "output": "dup.srt"}, {"input": "sample.vtt", "output": "dup.srt"}]}"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["batch", batch.to_str().unwrap()])
        .current_dir(&dir)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code().unwrap(), 1, "{stdout}");
    assert!(stdout.contains("duplicate output"), "{stdout}");
    // The first job's output survives intact.
    let dup = std::fs::read_to_string(dir.join("dup.srt")).unwrap();
    assert!(dup.contains("Welcome back to the kitchen"), "{dup}");
}

#[test]
fn benchmark_runs_and_reports_saving() {
    let (code, out, err) = run(&["benchmark"]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["token_saving"].as_f64().unwrap() > 3.0, "{out}");
    assert_eq!(v["timings"].as_array().unwrap().len(), 5);
}

#[test]
fn mcp_ping_and_tools_list() {
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n";
    let out = Command::new(bin())
        .args(["mcp"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    let mut child = out;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("\"serverInfo\":{\"name\":\"subkit\""),
        "{text}"
    );
    assert!(text.contains("check_subtitles"), "{text}");
    assert!(text.contains("fix_subtitles"), "{text}");
}

#[test]
fn version_prints() {
    let (code, out, _) = run(&["--version"]);
    assert_eq!(code, 0);
    assert!(out.contains("subkit 0.1.0"), "{out}");
}

#[test]
fn fix_protects_its_own_job_file() {
    let dir = workdir("fix-spec-preserved");
    copy_example(&dir, "sample.srt");
    let doc = r#"{"input":"sample.srt","output":"job.json"}"#;
    std::fs::write(dir.join("job.json"), doc).unwrap();
    let result = Command::new(bin())
        .current_dir(&dir)
        .args(["fix", "job.json"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(dir.join("job.json")).unwrap(), doc);
}

#[test]
fn batch_does_not_replace_other_sources_or_its_manifest() {
    let dir = workdir("batch-preserve-sources");
    copy_example(&dir, "sample.srt");
    let other = copy_example(&dir, "sample.vtt");
    let original = std::fs::read(&other).unwrap();
    let doc = r#"{"jobs":[
        {"input":"sample.srt","output":"sample.vtt"},
        {"input":"sample.srt","output":"batch.json"},
        {"input":"sample.vtt","output":"fixed.vtt"},
        {"input":"fixed.vtt","output":"next.vtt"}
    ]}"#;
    std::fs::write(dir.join("batch.json"), doc).unwrap();
    let result = Command::new(bin())
        .current_dir(&dir)
        .args(["batch", "batch.json", "--json"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["ok"], 2);
    assert_eq!(std::fs::read(other).unwrap(), original);
    assert_eq!(
        std::fs::read_to_string(dir.join("batch.json")).unwrap(),
        doc
    );
    assert!(dir.join("next.vtt").is_file());
}
