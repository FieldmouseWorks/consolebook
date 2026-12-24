# Contributing to Consolebook

Contributions are welcome — code, bug reports, UX and accessibility
improvements, documentation, and real-world 911 training feedback (always using
invented examples; never real agencies, people, or incidents).

Consolebook is pre-alpha. Before making a larger change, skim
[PRINCIPLES.md](PRINCIPLES.md) (the product constraints we won't compromise on)
and [docs/development.md](docs/development.md) (the map from domain area to
source files and tests). Repository-wide rules live in [AGENTS.md](AGENTS.md).

## Quickstart

### 1. Prerequisites

- **Rust**: install via [rustup](https://rustup.rs); `rust-toolchain.toml`
  selects the pinned toolchain automatically.
- **Node.js 24+**: build-time tool only for the SvelteKit interface (the
  deployed server binary does not require Node.js).

### 2. Run the demo or start developing

To explore a seeded installation right away:

```sh
cargo xtask demo
```

It builds the interface and server binary, seeds an invented agency's training
center on <http://127.0.0.1:7770>, prints accounts to sign in as, and deletes
its scratch data on Ctrl-C (`cargo xtask demo --port 8080` picks another port;
`--skip-build` reuses the existing build).

For fast local iteration on the UI and API together, run the Rust server in one
terminal and Vite's dev server (which proxies `/api` to `127.0.0.1:7770`) in
another:

```sh
cargo run -p consolebook-server -- --data-dir ./data serve
```

```sh
(cd web && npm ci && npm run dev)
```

For focused checks while iterating:

- Rust tests: `cargo test -p consolebook-server --test <capability>` (or `--lib`)
- Web typechecking: `(cd web && npm run check)`
- Single Playwright spec: `(cd web && npx playwright test e2e/<spec>.spec.ts)`
  after building the web bundle, running `cargo build -p consolebook-server`,
  and ensuring Chromium is installed (see
  [Build and verification](#build-and-verification) for Playwright Chromium or
  `CONSOLEBOOK_E2E_CHROMIUM`)

### 3. Pick an issue and open a pull request

1. Check open issues — look for **`good first issue`** or **`help wanted`** to
   start, start a [GitHub Discussion](https://github.com/FieldmouseWorks/consolebook/discussions),
   or open a **Question or domain feedback** / **Feature or work item** issue
   before starting a big change.
2. Fork the repository and create a branch for one primary issue.
3. Keep commit subjects and your PR title in `area: plain sentence` form
   (lowercase after the colon, no trailing period, no `feat:`/`fix:` prefix —
   for example, `drafts: preserve focus when saving ratings`).
4. Run the full local gate (`cargo xtask proof`, detailed below) before opening
   a ready-for-review PR.
5. Link the issue in your PR description (`Closes #N` when fully done, `Refs #N`
   for a partial slice).

## Issue, branch, and pull-request workflow

Non-trivial implementation, bug, refactor, documentation, operations, and
maintenance work uses one primary GitHub issue, an issue-linked branch, and a
pull request. Never push repository changes directly to `main`.

- Inspect the checkout and existing PR reviews; preserve unrelated edits.
- Search open and closed issues before filing a new one.
- Discuss broad domain or architecture changes before writing a large patch.
- Open PRs ready for review (not as drafts) and keep one task per PR rather
  than stacking dependent PRs.
- Commit subjects and PR titles follow `area: plain sentence`
  ([AGENTS.md](AGENTS.md#commits)).
- Security reports use private advisories per [SECURITY.md](SECURITY.md).

GitHub enforces the following on `main`:

- `main` changes only by squash-merged pull request with linear history, every
  review conversation resolved, and no force push or deletion. Administrators
  bypass only by merging a pull request, never by pushing.
- Required checks, on a branch up to date with `main`: `fmt-clippy-test`
  (`pr-gate.yml`), and `build-x86_64` and `build-aarch64` (`release.yml`).
  Renaming or removing these jobs, or changing the build matrix, leaves merges
  waiting on a check that never reports; update the ruleset in the same change.
- Tags `v*` cannot be deleted, updated, or moved, and published releases are
  immutable, so the release draft-upload-then-publish order is load-bearing.
- Actions must be GitHub-owned, or allowlisted here: burrow's `house` action
  for the house rules, and Conary's reusable `attest.yml` workflow for CI
  attestation. Every `uses:` is pinned to a full commit SHA; anything else
  fails before it runs. Secret scanning with push protection and CodeQL
  code scanning are enabled.

Dependencies move to their latest stable release where it makes sense; any
hold is written down with its reason, as the `.github/dependabot.yml` ignore
rules are. Dependabot proposes grouped weekly version updates after a 7-day
cooldown, and security updates as advisories appear.

See [docs/workflow.md](docs/workflow.md) for authority boundaries and the PR
lifecycle. The [roadmap](docs/roadmap.md) summarizes current milestone state.

## Engineering discipline

Fix causes and prove the contract, including in-scope defects and duplicated
authority. File exact-evidence issues for separate work. Heuristics may assist
discovery or presentation; authorization, integrity, retention, disposition,
and exports require typed contracts. Investigate intermittent failures rather
than retrying until green, and report exact failures. Design documents are not
runtime proof, and unit tests are not recovery drills. Use `thiserror` for
library errors and `anyhow` at application boundaries.

Keep modules focused on a domain capability. For Rust source files:

- Adding behavior to a file over 1,000 lines requires an ownership-based
  reorganization in the same issue or plan. Thin dispatch, registration, and
  re-export wiring may remain in a large hub.
- Before changing behavior in a file over 1,500 lines, name the ownership
  boundary being preserved or improved.
- Files over 2,500 lines require a reviewed decomposition path before major
  feature work unless the fix is urgent.
- Refactors name what moves, its new owner, persisted/public impact, and the
  focused proof. Avoid unrelated rewrites.

### Correct the class, not the instance

Agents and people extend the patterns they read, so the codebase is the most
durable instruction in the repository. Whenever a review, a failing check, or a
corrected agent exposes a recurring mistake, fix the class at the strongest
rung that applies, and name the rung in the PR:

1. **Codebase.** Make the mistake unrepresentable: a type, an exhaustive match,
   one owning API, a schema constraint or trigger.
2. **Mechanical enforcement.** Enforce it with the compiler, clippy, a test
   with a negative control, or a repository guard the gates run.
3. **Guidance.** Write it into `AGENTS.md`, this file, or the owning document —
   knowing guidance can be skipped.
4. **Review.** Rely on a reviewer noticing only when nothing stronger applies;
   at any volume this is a hole, not a control.

Keep one paved path per concern. A workaround, a duplicate path, or a comment
that justifies either is a defect: each copy makes the next copy likelier.
When an anti-pattern cannot be removed in the current slice, first add the
guard that stops new instances, then file the cleanup with exact evidence.

Decisions changing durable behavior get an ADR in `docs/decisions/`; changes
to `PRINCIPLES.md` require one. Schema changes use forward migrations. Portable
format changes update the specification, producer, verifier, and fixtures
together, with versioning governed by that format's contract.

## Build and verification

Use the Rust toolchain pinned in `rust-toolchain.toml` and npm's committed
lockfile. `web/package.json` declares Node.js `>=24`, and `@types/node` follows
that floor; CI builds with Node.js 24. Node.js is build-time only.

From the repository root, run in this order (the web build comes first
because the server embeds it):

```sh
scripts/check-guidance-names.sh
(cd web && npm ci && npm run check && npm run build)
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p consolebook-server
(cd web && npx playwright install chromium && npm run e2e)
```

`cargo xtask proof` (`crates/xtask`) runs this exact block, one line per step
from the repository root, stops at the first failure, and writes a local
receipt under the ignored `.proof/` (`--chromium PATH` uses the system-browser
line below; `--list` prints what it will run). The block is therefore
executable input: keep one command per line, and keep exactly one line running
`npm run e2e` and one documented `CONSOLEBOOK_E2E_CHROMIUM=/path/to/chromium`
alternative, or the runner refuses to run. The
[consolebook-proof skill](.agents/skills/consolebook-proof/SKILL.md) routes a
change to its focused proof before this full run.

`scripts/check-guidance-names.sh` is the rung-2 guard ensuring tracked
contributor/agent guidance stays vendor- and model-neutral. Its scanned set,
pattern list, and entrypoint-name allowlist live at the top of the script.

The explicit build supplies `target/debug/consolebook-server` for the browser
tests. The shared fixture starts a scratch installation per test on an
OS-assigned loopback port and waits for shutdown before deleting its data.
`npm run check` checks both Svelte code and browser-test TypeScript.
If a system Chromium is available, skip the browser download and run:

```sh
(cd web && CONSOLEBOOK_E2E_CHROMIUM=/path/to/chromium npm run e2e)
```

Linux browser dependencies can be installed with
`npx playwright install --with-deps chromium` from `web/`.
Run Unix diagnostic permission tests as an unprivileged user; they assert that
filesystem permissions deny writes, which a privileged runner can bypass.
The [pr-gate workflow](.github/workflows/pr-gate.yml) runs the guidance guard,
format, clippy, web build and check, Rust tests against the embedded interface,
and the browser suite on pull requests and pushes to `main` (attesting passing
runs via Conary on pushes to `main`, `workflow_dispatch`, and same-repo PRs
when `.github/*` is unchanged). The [release workflow](.github/workflows/release.yml)
builds the static Linux archives and installs and upgrades them on a systemd
runner. The [code-scanning workflow](.github/workflows/code-scanning.yml) runs
CodeQL directly via `github/codeql-action` for `actions`,
`javascript-typescript`, and `rust`. The [house workflow](.github/workflows/house.yml)
holds each pull request to the house rules a machine can read, its title and
body included. Focused local tests help development but do not replace required
gates. Preserve exact failure evidence and report only commands actually run;
an unexplained failure is not a reason to retry.

## Documentation and fixtures

State what is implemented, what is proposed, and what was verified. Link to
the owning specification or decision instead of duplicating it. Update the
roadmap when milestone state changes and the development map when ownership
moves. Do not put session transcripts, transient branch inventories, or
verification claims without a named revision into guidance files.

For documentation changes, review the diff, run `git diff --check`, check
changed relative links and heading anchors, and validate any edited
issue-template YAML. Compare documented commands with package scripts and the
existing PR gate. When changing agent instructions, inspect the applicable
global/project chain including any tool-specific override or nested instruction
file, and check a fresh session when the host supports it; otherwise record
that limitation. These checks supplement the required build and browser gates
above; there is no documentation-only exemption.

All fixtures, screenshots, examples, and seed data use invented agencies,
people, incidents, identifiers, narratives, and schedules. Real operational
material and credentials never enter the repository or public issue text.
Remove sensitive values from diagnostic output before sharing it.

## Community and conduct

Participation in Consolebook is governed by our
[Code of Conduct](CODE_OF_CONDUCT.md). Security vulnerabilities should be
reported privately per [SECURITY.md](SECURITY.md).

## Licensing contributions

Consolebook is licensed under AGPL-3.0-only. Contributions use the same terms.
The project requires neither a separate contributor license agreement nor a
broad relicensing grant.
