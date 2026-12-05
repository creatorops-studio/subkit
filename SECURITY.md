# Security policy

## Reporting a vulnerability

Do not open a public issue. Email the maintainer via the contact listed on
https://creatorops-studio.com and describe the issue, the affected
version, and steps to reproduce. We will acknowledge within 5 business days.

## Scope notes

- This tool reads subtitle files (SRT/VTT/ASS) and fix-spec JSON files
  you point it at and writes subtitle files you point it at. It never
  uploads anything anywhere: the free build makes zero network calls.
- It only parses subtitles as text — it contains no video or audio
  code, no codecs, no H.264/x264/OpenH264, and never executes code
  from a file. File contents are treated as untrusted data and
  validated before use.
- Output files are opened with `O_NOFOLLOW` on Unix: a symlinked output
  path is refused instead of truncating the symlink's target. Input
  files must be regular files (no FIFOs, no devices) and are size-capped
  before they are read.
- The MCP server runs over stdio with your privileges; stdin lines are
  capped at 1 MiB (an over-long line is drained and rejected, the server
  keeps serving). See the trust boundary note in the README's MCP section.
- Audit history: `~/workspace/security-audits/subkit/run-1/` (findings
  fixed at source; see REPORT.md there).
