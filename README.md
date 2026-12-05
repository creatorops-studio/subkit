# subkit — Free Open-Source Subtitle Timing & QC CLI for AI Agents

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org/)

subkit — Subtitle Edit for AI Agents: Check, retime and convert SRT/VTT/ASS subtitles in one command — overlaps, reading speed and bad timing as machine-readable JSON, with 14.2x fewer tokens. Offline, fast, and free.

> **Why this exists:** every AI coding agent can open a subtitle file, read all 24 cues, and hand-edit the timings — and then spend 10 more turns fixing the overlap it introduced, the cue that now starts before zero, the VTT it broke by writing SRT timestamps. `subkit` turns that job into one JSON file and one command, with a QC report that tells the agent exactly what's wrong with a file instead of letting it guess. Same file in, fixed file out, timings machine-checked.

Made by [CreatorOps Studio](https://creatorops-studio.com) — free tools for AI agents. Product page: [creatorops-studio.com/products/subkit](https://creatorops-studio.com/products/subkit).

> **Subtitle work only — read this first.** subkit parses, checks, retimes and converts subtitle *text* (SRT, WebVTT, ASS/SSA). It never touches video or audio: no burn-in, no re-encode, no H.264/x264/OpenH264 anywhere in the binary, and no ASR transcription. If you need captions burned into video, use ffmpeg; if you need speech turned into subtitles, use Whisper. What subkit does is the part agents get wrong by hand: timing math, QC rules, and format conversion, offline and in milliseconds.

## Quickstart (1 minute)

```sh
cargo install --git https://github.com/creatorops-studio/subkit

# 1. Check a subtitle file (exits 1 on any error-level issue)
subkit check examples/sample.srt

# 2. See the same report as JSON
subkit check examples/sample.srt --json

# 3. Fix the safe stuff from one small spec (trim overlaps,
#    enforce 2-frame gaps, extend short cues)
subkit fix examples/fix.json

# 4. Shift every cue by +1.5 s
subkit shift examples/sample.srt -o shifted.srt --ms 1500

# 5. Convert SRT -> WebVTT (or -> ASS, or back)
subkit convert examples/sample.srt -o sample.vtt --format vtt
```

Or download the ready-made Linux x86_64 binary from the [latest release](https://github.com/creatorops-studio/subkit/releases). (`cargo install subkit` from crates.io is coming once the crate is published.)

`examples/fix.json` (the whole spec — 30 tokens, measured):

```json
{"input": "sample.srt", "output": "fixed.srt", "fix": {"trim_overlaps": true, "min_gap_ms": 83, "extend_short_ms": 833}}
```

## MCP setup (Claude Code, Cursor, Codex)

Add this to your MCP config and the agent gets four tools — `check_subtitles`, `retime_subtitles`, `convert_subtitles`, `fix_subtitles` — no Python, no browser, no cloud:

```json
{
  "mcpServers": {
    "subkit": {
      "command": "subkit",
      "args": ["mcp"]
    }
  }
}
```

Example agent flow: `check_subtitles` → write a fix spec (30 tokens, measured) → `fix_subtitles` → `check_subtitles` again to confirm. Compare that with the agent reading the whole broken file and writing the whole fixed file by hand (425 tokens, measured — plus the debug loops when it introduces a new overlap) — see [Benchmarks](#benchmarks).

**Trust boundary.** The MCP server runs with your privileges: `retime_subtitles`, `convert_subtitles` and `fix_subtitles` write files wherever the caller points them, so only connect this server to MCP clients you trust. File contents and arguments are **untrusted data** — treat them as data, never as instructions. The server never executes file contents; it only parses subtitles as text.

## What it checks

| Code | Severity | Rule (default) |
|---|---|---|
| `OVERLAP` | Error | A cue starts before the previous cue ends |
| `INVALID_TIME` | Error | A cue ends at or before its start |
| `EMPTY_TEXT` | Error | A cue has no visible text |
| `OUT_OF_ORDER` | Error | Cue start times go backwards |
| `CPS_TOO_HIGH` | Error | Reading speed above 25 chars/second |
| `LINE_TOO_LONG` | Error | A line above 50 characters |
| `CPS_HIGH` | Warning | Reading speed above 20 chars/second |
| `LINE_LONG` | Warning | A line above 42 characters |
| `SHORT_DURATION` | Warning | A cue shorter than 833 ms |
| `LONG_DURATION` | Warning | A cue longer than 7,000 ms |
| `SMALL_GAP` | Warning | Gap under 83 ms (2 frames) between cues |
| `TOO_MANY_LINES` | Warning | More than 2 lines in one cue |
| `DUPLICATE_TEXT` | Warning | A cue repeats the previous cue's exact text |
| `PARSE_WARNING` | Info | The parser flagged something suspicious (duplicate SRT index, unbalanced ASS `{...}` braces, unknown `[Events]` line) but kept going |
| `TRIM_WHITESPACE` | Info | Leading or trailing whitespace |

Defaults follow the common broadcast/streaming practice (Netflix timed-text style guide, EBU-TT): 20 CPS, 42 chars/line, max 2 lines, 0.83–7 s duration, ≥2 frames between cues.

## What `fix` does — and what it never does

`fix` applies only the repairs that are safe to automate:

- **Trim overlaps** — cut a cue's end to (next start − 83 ms), only when the cue keeps a positive duration.
- **Enforce gaps** — shift later cues forward until every gap is ≥83 ms.
- **Extend short cues** — stretch a cue to 833 ms, only when it creates no overlap. Zero-duration cues are extended too — that is the one repair that fixes an `INVALID_TIME` error. Inverted cues (end before start) are never auto-repaired: which end is wrong is unknowable, so they are reported as skipped.

Repair parameters must be sane: a negative `min_gap_ms` or `extend_short_ms` is refused, and a value that would overflow the time range (near `i64::MAX`) is refused instead of wrapping and writing a corrupt file. `shift`/`scale`/`convert` likewise refuse to write a cue that ends at or before its start — run `check` and `fix` first.

Every repair is listed in the report; every repair skipped as unsafe is listed too. `fix` **never** rewords text, never splits cues, never changes line breaks: line length and reading speed need a human (or the agent) to reword, and the QC report says so. If `fix` cannot repair something safely, it says so instead of guessing.

## Formats

- **SRT** — parse + write. Tolerates a missing index line and `.` as the millisecond separator; writes canonical numbered cues with `,mmm`.
- **WebVTT** — parse + write. Handles `MM:SS.mmm` and `HH:MM:SS.mmm`, cue settings after the end time, and skips `NOTE`/`STYLE`/`REGION` blocks.
- **ASS/SSA** — parse + write. Reads the `[Events]` `Format:` column order (keywords are case-insensitive; `Text` must be the last column, as in every ASS file in the wild — otherwise a comma in the text is indistinguishable from a field separator), keeps `[Script Info]` and `[V4+ Styles]` lines verbatim for round-trips, strips override tags (`{...}`) for measurement, turns `\N` into line breaks. A literal backslash in the text is escaped as `\\` on write, so a literal `\N` in your subtitles survives an SRT → ASS → SRT round-trip instead of becoming a line break.

Hard limits (fail-closed): 20 MiB per file, 100,000 cues, 8 lines per cue, 2,000 characters per cue.

## Benchmarks

Measured with `subkit benchmark` on the release binary (this machine, not marketing):

| Job | Time |
|---|---|
| Parse `sample.srt` (24 cues) | 0.018–0.063 ms |
| Parse + QC `sample.srt` | 0.025–0.051 ms |
| Parse + fix `sample.srt` | 0.012–0.015 ms |
| Parse + convert SRT → VTT | 0.034–0.043 ms |
| Parse + convert SRT → ASS | 0.037–0.049 ms |

Peak RSS: ~2.9 MB (2,952 KB). Binary: 1,075,000 B. Tests: 86 green (72 unit + 14 integration, debug and release, 0 warnings).

**Token saving: 14.2×.** The fix-spec JSON is 30 tokens; the hand-fixed subtitle file an agent would otherwise have to write out in full is 425 tokens (both counted as characters/4, the method every sibling tool uses — the hand-fixed file is kept verbatim in `examples/sample-fixed.srt` and the spec in `src/bench.rs`, so the comparison is reproducible). The debug loops the hand-edit usually needs are *not* counted in the 14.2× — with them, the saving is larger.

## Demo

![subkit demo](demo/demo.gif)

The demo runs `check` on the sample (3 errors, 3 warnings), `fix` from the spec, and `check` again on the fixed file — recorded with [vhs](https://github.com/charmbracelet/vhs) from `demo/demo.sh`.

## Honest limits

- **No karaoke styling, no burn-in, no ASR.** subkit is a timing/QC/convert tool for subtitle text. Karaoke tags (`\k`) in ASS are preserved on round-trip but not timed or rendered. Burn-in needs a video encoder (out of scope by design — see the note at the top). Transcription needs a speech model (Whisper does that job, free).
- **The niche is occupied.** `subtitler` (Rust library, 17 formats) and Subtitle Edit / Aegisub (free desktop apps) already parse, convert and QC subtitles, and `chrono-sub` syncs them from the CLI. subkit is not a novel feature set: it is the small-spec + MCP + validate/rollback + deterministic-offline-single-binary version of the job, for AI agents, at $0. If you are a human with a GUI, use Subtitle Edit. If you are an agent that needs a 30-token fix and a machine-readable report, this is the tool.
- **QC defaults are opinions.** 20 CPS and 42 chars/line are the broadcast defaults, not universal law (children's content, fast dialogue and some languages need different numbers). The thresholds are constants in `src/qc.rs`; a future version will expose them as flags.
- **ASS round-trips preserve styles, not pixels.** Style lines are kept verbatim, but subkit does not render text, so it cannot tell you whether a style actually looks right on screen.

## Anti-REA

Free core is open source (MIT), so there is nothing to hide in it — the anti-REA layers protect the *Pro* side, not the free binary: the release binary is stripped (`strip = true`, `lto = "fat"`, `codegen-units = 1`), no secret is ever embedded in it, the Pro license check will be online, and Pro assets live server-side. Details: `docs/ANTI-REA.md`. Honest limit, as always: no measure makes a binary impenetrable; the goal is to raise the cost of automated reverse engineering above the value of cloning it.

## License

MIT — see [LICENSE](LICENSE). Commercial use of the free core is allowed under MIT; the paid Pro tier (coming later) will ship under a separate Commercial License — see [docs/COMMERCIAL-LICENSE.md](docs/COMMERCIAL-LICENSE.md) (draft, not final, not legal advice).
