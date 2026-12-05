# Anti-REA notes — subkit

REA = an AI-agent framework (LLM + Ghidra/ILSpy + SMT solver) reversing
a binary into clean source in minutes.

## What applies here

The free core of subkit is open source (MIT) — there is nothing to
hide in it, and the source is public on GitHub. Anti-REA measures
therefore protect the **future Pro part** (license check, Pro
assets/preset packs), not the open core.

Free layers shipped in v0.1.0:

1. **Strip symbols** — release profile `strip = true`. Verified:
   `nm target/release/subkit` reports "no symbols", `file` reports
   "stripped".
2. **Release profile** — `lto = "fat"` + `codegen-units = 1` in
   `Cargo.toml`.
3. **No secrets in the binary** — checked by the `upload-security-audit`
   gate before every push: `rg` secret scan over source, staged files
   and the release binary, plus a `strings` scan of the binary.
4. **Online license check for Pro later** — not built yet (Pro starts
   only after all 20 free apps are done, per the department order).
5. **Pro assets server-side** — Pro preset packs will live in the
   Cloud API or on the server, never in the free build.

## Honest limit

No measure makes a binary invulnerable. The goal is to raise the cost
of automated reverse engineering above the value of cloning it. For
subkit the honest limit is sharper than most: the free synthesis
core is small and fully open, so anyone can re-implement it — the
protectable value is the Pro preset packs and the license check, both
of which stay server-side. The REA surface that matters most is the
Pro license check in the future Pro binary, not this free build.
