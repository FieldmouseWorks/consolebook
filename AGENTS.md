# Repository Guidelines

Consolebook is pre-alpha training-record software for emergency communications
centers: one Rust executable, one SQLite data directory, and a static SvelteKit
UI. No required external services, telemetry, or production Node.js runtime.

<!-- house:rules v1 begin. Copied from FieldmouseWorks/burrow house/rules.md, verbatim. Change it there, not here. -->
## House rules

Repo-specific sections add to these and win where they are more specific.

- Fix root causes, not symptoms: avoid shims, silent fallbacks, or untracked half-migrations, and delete replaced paths in the same change.
- Extend existing shared code and docs instead of duplicating them; link to a fact's single home rather than restating it.
- Prefer making mistakes impossible in code, types, tests, or checks over adding more prose rules.
- Report only checks you actually ran and their results; keep local and CI results separate. New checks should be proven to fail on the bug they target.
- Keep going on authorized work without re-asking for what was already asked.
- Never commit secrets, tokens, personal data, or anything listed under this file's `Private` section.
- Use `Closes #N` only when an issue is fully done; otherwise `Refs #N`.
- Keep code files modular (1,000 non-test lines backstop, enforced by CI's `house/file-size` check unless waived in `file-size-allow`).

### Commits

Use `area: plain sentence` (lowercase after the colon, no trailing period, no `feat:`/`fix:`). PR titles use the same format. Keep the machine's git identity so commits stay verified.
<!-- house:rules end -->

## Where things live

Read only what the task needs:

- Source map, build, and local dev: [docs/development.md](docs/development.md) (links ADRs and specs by area).
- Workflow and authority: [docs/workflow.md](docs/workflow.md).
- Milestones: [docs/roadmap.md](docs/roadmap.md), then the task's issue.
- Product contracts: [PRINCIPLES.md](PRINCIPLES.md), [docs/architecture.md](docs/architecture.md),
  [domain-model.md](docs/domain-model.md), [records-integrity.md](docs/records-integrity.md).

Server: `crates/consolebook-server/` (`src/` services + thin CLI, `migrations/` persisted constraints, `tests/` integration tests). UI: `web/src/` and `web/e2e/`. Note: `sessions.rs` is login sessions; `training_sessions.rs` is training periods.

## Non-negotiable contracts

Finalized records are immutable, configuration is versioned and pinned, operational dates are agency-local, authorization lives in domain services, startup fails closed, migrations are forward-only, and durable behavior changes need an ADR (see [Code Review Rules](#code-review-rules) and [PRINCIPLES.md](PRINCIPLES.md)). Use invented agencies, people, and incidents only ([Private](#private)); report security issues via `SECURITY.md`.

## Work and verification

- Non-trivial work uses one primary issue, an issue-linked branch, and a PR; never push to `main`.
- Tracked guidance never names models or vendors (`scripts/check-guidance-names.sh`).
- Full local gate: `cargo xtask proof` (runs the sequence in [CONTRIBUTING.md](CONTRIBUTING.md); `nix flake check` runs the hermetic subset).
- Machine-local notes belong in ignored local files; `CLAUDE.md`, `.agents/rules/`, and `.github/copilot-instructions.md` only point here.

<!-- house:prs v1 begin. Copied from FieldmouseWorks/burrow house/prs.md, verbatim. Change it there, not here. -->
## Pull requests

- One task, one PR: finish the task and open one ready-for-review PR (never draft, no stacks). Rule or workflow changes land in their own PR first.
- Answer every review finding, push fixes or explain why not, resolve all threads, and merge once CI is green.
<!-- house:prs end -->

A PR touching an ADR or `PRINCIPLES.md` is settled the same way and then waits
for the owner's merge.

## Code Review Rules

<!-- house:review v1 begin. Copied from FieldmouseWorks/burrow house/review.md, verbatim. Change it there, not here. -->
For reviewers, the review bot included. Flag as P1:

- a change that makes a check pass without fixing the thing it checks
- tests or checks weakened, skipped or deleted to get green
- secrets, tokens or personal data in the diff or the logs it adds
- behavior changed beyond what the PR says it does
<!-- house:review end -->

Also flag as P1:

- real agencies, people, incidents or operational records in fixtures, docs or
  logs (only invented ones belong here)
- a migration that edits an existing one instead of moving forward, or changes
  persisted constraints without saying so
- a durable behavior change with no ADR, or a `PRINCIPLES.md` change without one
- `unsafe`, or new sensitive content in logs
- an action outside the allowlist in CONTRIBUTING.md, or one not pinned to a
  full commit SHA
- release order broken: tags and published releases are immutable, so the
  draft-upload-then-publish sequence is load-bearing
- new behavior added to a Rust module over the size limits in CONTRIBUTING.md
  without the reorganization they require
- a finalized record changed or deleted in place instead of through a
  successor version or amendment, or a finalized record that no longer pins
  its configuration and presentation snapshots
- capability or scope decided in an HTTP handler, the UI or a heuristic
  instead of the domain service that owns it
- startup storage checks that fail open, or `doctor` creating, migrating or
  changing state
- operational dates taken from UTC instead of the agency's local date, or
  durations and ordering computed from local times

## Private

Never committed, logged, or put in issues (stricter than the house rule: tests
and logs included):

- Real records, operational material, and anything from a real agency,
  person, or incident. Fixtures, examples, and seed data are invented.
- Personal data and credentials, including first-run setup codes beyond the
  documented ADR 0004 output.
- Security reports, which go through `SECURITY.md` privately.
- Machine-local agent preferences and session handoffs, kept in the files
  `.gitignore` lists for them.
