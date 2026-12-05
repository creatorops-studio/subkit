# Reddit drafts — subkit
# DRAFT ONLY. DO NOT POST. Posting needs the boss's approval (Reddit
# account u/IKnowSecretOfLife — main chat handles posting).
#
# Rules VERIFIED 5 Dec 2026 by a read-only browser check of the rule
# pages (verbatim) for the subs below. Re-check at posting time; rules change.
# - r/opensource: ALLOWED with conditions (self-promo <10% of posts;
#   repo must have an OSI LICENSE file — MIT, OK; take part in the
#   discussion afterwards; flair "Promotional"). TIMING: the account
#   already has ONE combined promo post for the first 3 tools — do NOT
#   post this subkit post until that post has aged AND the account has
#   made community contributions in between, or the <10% rule breaks.
#   Check the account's promo ratio at posting time. The combined post
#   stays as the first 3 tools only (boss approved it as such) — subkit
#   gets its own LATER post, it is NOT added to the combined post.
# - r/rust: NO standalone showcase now. No "Showcase" flair exists; Rule 7
#   (No Code Dump) + the 4-month rule: this tool launched 5 Dec 2026, so
#   it fails the 4-month condition. Use the combined comment in the
#   weekly "What's Everyone Working on This Week?" thread instead — see
#   REDDIT-DRAFT-COMBINED.md (add subkit to that comment if it is still
#   the same week, otherwise its own short comment). Revisit a standalone
#   post after 4 months of regular development + a full write-up
#   (README does not count).
# - r/subtitles, r/VideoEditing, r/ffmpeg: RULES NOT CHECKED YET — do NOT
#   post until verified the same way as the others. No draft post below
#   for these subs until then.
#
# The old pattern (r/rust Showcase post, standalone r/opensource post
# right after the combined post) is DROPPED — it breaks the rules above.
# Do not use it.

## r/opensource — LATER post (flair: Promotional; only after the combined 3-tool post has aged + community contributions in between)

**Title:**
subkit — free open-source subtitle timing & QC: one JSON spec in, fixed SRT/VTT/ASS out, offline, Rust + MCP

**Body:**
I built this — a free (MIT) offline subtitle timing & QC CLI in Rust. Check, retime and convert SRT/VTT/ASS files: overlaps, reading speed (CPS), too-short/too-long cues, gaps under 2 frames, line length, line count, empty cues, out-of-order cues — as machine-readable JSON. MCP server with 4 tools for Claude Code / Cursor / Codex.

subkit — Subtitle Edit for AI Agents: Check, retime and convert SRT/VTT/ASS subtitles in one command — overlaps, reading speed and bad timing as machine-readable JSON, with 14.2x fewer tokens. Offline, fast, and free. (14.2x measured on the sample file in the repo: a 30-token fix spec vs the 425-token hand-rewritten subtitle file for the same job.)

One thing to be explicit about: the niche is occupied — Subtitle Edit and Aegisub already do this for humans with a GUI, and the Rust library `subtitler` covers 17 formats. subkit is not a novel feature set. What it is: the small-spec + MCP + validate/rollback + deterministic-offline-single-binary version of the job, for AI agents, at $0. It never touches video or audio (no burn-in, no H.264, no ASR) — subtitle text only, by design.

Quickstart:
```
cargo install --git https://github.com/creatorops-studio/subkit
subkit check examples/sample.srt
subkit fix examples/fix.json
```

Repo: https://github.com/creatorops-studio/subkit

## r/rust — weekly thread comment only (no standalone post)

Add one line to the combined "What's Everyone Working on This Week?" comment if it is still the same week, otherwise its own short comment in that week's thread:

"subkit — subtitle timing & QC CLI in Rust (SRT/VTT/ASS parse + validate + convert, 15 QC rules, MCP server). One JSON fix spec in, fixed subtitle file out, offline. 14.2x fewer tokens than hand-rewriting the file for the same fix (measured). Repo: https://github.com/creatorops-studio/subkit — I built these tools for AI agents; feedback welcome."
