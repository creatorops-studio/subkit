# SEO page content — subkit (for https://creatorops-studio.com/products/subkit)
# Prepared by the free-round builder. The SEO team adds this page to the
# website AFTER the repo is live. Do not publish before the repo exists.

## Page meta
- Slug: /products/subkit
- Title: subkit — Free Open-Source Subtitle Timing & QC CLI for AI Agents | CreatorOps Studio
- Meta description: Check, retime and convert SRT/VTT/ASS subtitles from one JSON spec with a free offline Rust CLI. Overlaps, reading speed, bad timing as machine-readable JSON. MCP server for Claude Code, Cursor & Codex. No cloud, no API key. MIT licensed.
- Keywords: subtitle qc cli, srt validator, subtitle timing fix, srt to vtt converter, ass subtitle tool, subtitle cps check, mcp subtitles, claude code subtitles
- Canonical: https://creatorops-studio.com/products/subkit
- Repo: https://github.com/creatorops-studio/subkit

## JSON-LD (SoftwareApplication)
```json
{
  "@context": "https://schema.org",
  "@type": "SoftwareApplication",
  "name": "subkit",
  "applicationCategory": "DeveloperApplication",
  "operatingSystem": "Windows, macOS, Linux",
  "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
  "license": "https://opensource.org/licenses/MIT",
  "programmingLanguage": "Rust",
  "url": "https://creatorops-studio.com/products/subkit",
  "downloadUrl": "https://github.com/creatorops-studio/subkit",
  "softwareVersion": "0.1.0",
  "description": "Free open-source subtitle timing & QC CLI for AI agents — check, retime and convert SRT/VTT/ASS subtitles in one command, offline, in Rust. MCP server included."
}
```

## H1
subkit — Free Open-Source Subtitle Timing & QC CLI for AI Agents

## Intro (answers the search query in the first paragraph — OPTIMIZED hook, boss chốt 5 Dec 2026 17:00, use verbatim)
subkit — Subtitle Edit for AI Agents: Check, retime and convert SRT/VTT/ASS subtitles in one command — overlaps, reading speed and bad timing as machine-readable JSON, with 14.2x fewer tokens. Offline, fast, and free.

## H2 sections
### One JSON spec, one fixed subtitle file
Overlaps trimmed, 2-frame gaps enforced, short cues extended — declared in one small fix spec, applied in one command. No Python, no hand-editing the whole file, no new overlap introduced by the fix itself.

### A QC report your agent can actually use
Fifteen checks with severity, cue number and a fix suggestion: overlaps, reading speed (CPS), too-short/too-long cues, gaps under 2 frames, line length, line count, empty cues, out-of-order cues, plus parser warnings (duplicate index, unbalanced ASS braces) surfaced as Info. Machine-readable with `--json`; exits 1 on any error, so CI can gate on it.

### Built for AI agents first
MCP server with four tools (`check_subtitles`, `retime_subtitles`, `convert_subtitles`, `fix_subtitles`). One subtitle fix that used to cost an agent 425 tokens of hand-rewritten file now costs 30 tokens of fix spec (14.2× saving, measured — see the repo README for the full benchmark).

### Subtitle work only — stated up front
subkit parses, checks, retimes and converts subtitle *text* (SRT, WebVTT, ASS/SSA). It never touches video or audio: no burn-in, no re-encode, no H.264 anywhere, no ASR transcription. Subtitle Edit and Aegisub already do this job for humans with a GUI, and the Rust library `subtitler` covers 17 formats — we say so plainly in the README.

### Free, offline, MIT
Single static binary, no cloud, no account. Free core is 80% of a real subtitle QC tool; Pro (coming later, $10–29/month) adds karaoke timing, style presets, batch cloud API and a Cloud API.

## FAQ (for the page + AI search)
- **Is subkit really free?** Yes — MIT licensed, free core forever. Pro is a separate paid tier for karaoke/style/batch features.
- **Does it work offline?** Yes. 100% local; no network calls at all in the free build.
- **Which formats?** SRT, WebVTT and ASS/SSA — parse, check, retime and convert between all three.
- **Does it burn subtitles into video?** No — subtitle text only, no video encode, no H.264. Use ffmpeg for burn-in.
- **Does it transcribe speech?** No — no ASR. Use Whisper for transcription, then subkit for timing and QC.
- **How do I use it with Claude Code?** Add the MCP server block from the repo README to your MCP config; the agent gets `check_subtitles`, `retime_subtitles`, `convert_subtitles`, `fix_subtitles`.
- **What does `fix` not do?** It never rewords text, never splits cues, never changes line breaks — line length and reading speed need rewording, and the QC report says so.

## Screenshots / media to capture for the page
- Terminal: `check` output on the sample file (3 errors, 3 warnings) + `fix` + `check` again on the fixed file.
- Before/after of the sample SRT around the overlap (cue 5/6).
- Architecture diagram (optional): agent -> MCP -> subkit -> fixed.srt.
