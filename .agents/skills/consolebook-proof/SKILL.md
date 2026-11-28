---
name: consolebook-proof
description: Run focused checks while iterating, then run the full CONTRIBUTING.md gate sequence with cargo xtask proof before opening or updating a PR.
---

# Consolebook proof

`CONTRIBUTING.md` owns the gate sequence and prerequisites; `docs/development.md` owns the area-to-test map.

## 1. Focused iteration checks

| Area | Focused command |
| --- | --- |
| Server domain/HTTP (`crates/consolebook-server/src/`) | `cargo test -p consolebook-server --test <capability>` or `--lib` |
| Migrations / constraints | Integration tests for the persisted contract (e.g. `--test enrollment_event_schema`, `--test doctor_read_only`) |
| Web UI / API client (`web/src/`) | `(cd web && npm run check)`; for E2E: build web + server, then `(cd web && npx playwright test e2e/<spec>.spec.ts)` |
| Docs / guidance | `scripts/check-guidance-names.sh` and `git diff --check` |
| `crates/xtask` | `cargo test -p xtask` and `cargo xtask proof --list` |

## 2. Full local gate

Run from anywhere in the repo (no docs-only exemption):

```sh
cargo xtask proof                     # Playwright-managed Chromium
cargo xtask proof --chromium PATH     # system / Nix-store Chromium (or CONSOLEBOOK_E2E_CHROMIUM)
```

`cargo xtask proof` reads the exact `sh` sequence from `CONTRIBUTING.md`, stops at the first failure, and writes a new directory under `.proof/` containing `receipt.md`, `receipt.json`, step logs, and `e2e-report.json`. Run unprivileged so Unix permission tests remain valid (under root in a disposable container, drop `dac_override`, `dac_read_search`, and `fowner` with `setpriv`).

Post `receipt.md` (labeled as a local result) on the issue/PR and link the hosted `pr-gate` run separately. If you edit the candidate after running proof, rerun it.
