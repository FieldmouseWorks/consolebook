# Development Guide

This map routes contributors and agents to the implementation and its
authorities. [AGENTS.md](../AGENTS.md) owns repository rules;
[CONTRIBUTING.md](../CONTRIBUTING.md) owns build gates and contribution rules.
[Workflow](workflow.md) owns authority boundaries and the PR/proof loop;
[roadmap](roadmap.md) is the current-state entry point.

## Choose context by task

Read the relevant row, then the specific service, migration, and test involved.
ADRs record decisions; format documents specify portable bytes; source and
tests show what is implemented. [Roadmap](roadmap.md) owns milestone status.

| Task | Start in `crates/consolebook-server/src/` | Supporting context |
| --- | --- | --- |
| Process, storage, diagnostics | `main.rs`, `data_dir.rs`, `storage.rs`, `doctor.rs` | [Architecture](architecture.md), [ADR 0003](decisions/0003-sqlite-connection-invariants.md), [ADR 0016](decisions/0016-read-only-diagnostics.md), [ADR 0029](decisions/0029-doctor-migration-verdict.md) |
| Backups and restore | `backup.rs`, `backup_copy.rs`, `scheduler.rs`, `restore.rs`, `serve_lock.rs` | [ADR 0006](decisions/0006-backup-scheduling-and-restore.md), [ADR 0024](decisions/0024-off-server-backup-copies.md), [ADR 0027](decisions/0027-backup-copy-encryption.md), [Restore drill](restore-drill.md), `../../../scripts/restore-drill/` |
| Setup, login, recovery | `setup.rs`, `users.rs`, `sessions.rs`, `secrets.rs`, `public_url.rs` | [ADR 0004](decisions/0004-local-authentication.md), [ADR 0025](decisions/0025-public-url-and-secure-cookies.md) |
| Capabilities and assignments | `capabilities.rs`, `assignments.rs`, `draft_access.rs` | [ADR 0010](decisions/0010-service-owned-authorization-boundary.md), [Domain model](domain-model.md) |
| Program configuration | `programs.rs`, `programs/content.rs`, `programs/persistence.rs`, `program_export.rs` | [ADR 0007](decisions/0007-program-version-configuration-model.md), [Program format](formats/program-version-export.md) |
| Enrollment and training sessions | `enrollments.rs`, `lifecycle.rs`, `training_sessions.rs`, `session_membership.rs`, `session_time.rs` | [ADR 0008](decisions/0008-session-draft-and-attribution-model.md), [ADR 0009](decisions/0009-session-local-time-resolution.md), [ADR 0018](decisions/0018-enrollment-event-reference-shape.md) |
| Drafts and review | `evaluation_drafts.rs`, `evaluation_drafts/workspace.rs`, `draft_content.rs`, `draft_review.rs` | [ADR 0008](decisions/0008-session-draft-and-attribution-model.md), [ADR 0010](decisions/0010-service-owned-authorization-boundary.md) |
| Finalization and canonical bytes | `finalization.rs`, `canonical.rs`, `record_envelope.rs` | [Integrity](records-integrity.md), [ADR 0011](decisions/0011-canonical-record-format-and-finalization.md) |
| Acknowledgments and amendments | `acknowledgments.rs`, `amendments.rs` | [Domain model](domain-model.md), [ADR 0012](decisions/0012-amendment-reopening-state-machine.md) |
| Summaries and signoffs | `summaries.rs`, `task_signoffs.rs` | [ADR 0013](decisions/0013-weekly-summaries-and-task-signoffs.md), [ADR 0021](decisions/0021-trainee-signoff-history-read.md) |
| Record exports | `record_export.rs`, `export_stream.rs`, `export_verify.rs`, `zip_container.rs` | [ADR 0014](decisions/0014-record-export-format.md), [Export format](formats/record-export.md) |
| Trainee packets | `trainee_packet.rs`, `packet_verify.rs` | [ADR 0015](decisions/0015-trainee-packet.md), [ADR 0017](decisions/0017-packet-pin-timeline-verification.md), [Packet format](formats/trainee-packet.md) |
| Installation exports | `installation_export/`, `installation_verify.rs` | [ADR 0028](decisions/0028-installation-export.md), [Installation format](formats/installation-export.md) |
| Retention policy and holds | `retention.rs`, `retention/`, `retention_http.rs` | [ADR 0020](decisions/0020-retention-policy-and-hold-administration.md), [ADR 0030](decisions/0030-lawful-disposition-scope-and-recovery.md), [Disposition scope](disposition-scope.md), [Operator guide](retention.md); runtime disposition remains [#64](https://github.com/FieldmouseWorks/consolebook/issues/64) |
| Web shell and HTTP | `http.rs`, `web_assets.rs`, `notices.rs`, domain `*_http.rs` modules | [ADR 0005](decisions/0005-embedded-web-interface.md), web map below |
| Versions and releases | `lib.rs` (`VERSION`, `BUILD_COMMIT`), `../build.rs`, `tests/release_version.rs` | [ADR 0022](decisions/0022-product-versioning.md), [Releasing](releasing.md), [Changelog](../CHANGELOG.md) |
| Install, packaging, setup checklist | `getting_started.rs`, `../../../install/`, `../../../scripts/package-release.sh` | [ADR 0023](decisions/0023-linux-installation-lifecycle.md), [ADR 0026](decisions/0026-release-distribution-and-provenance.md), [Install guide](install.md), [Releasing](releasing.md), [release workflow](../.github/workflows/release.yml) |
| Preview operations | Separate host installation | [Preview runbook](preview.md) |

`lib.rs` exposes the library modules. Integration tests in
`crates/consolebook-server/tests/` are named by capability; migration files in
`crates/consolebook-server/migrations/` own schema, constraints, and triggers.
Read both when changing a persisted contract. Test credentials come from
`tests/support/` (`mod support;`), which generates them at run time, except
the allowlisted compatibility fixture in `tests/upgrade_compat.rs`;
`tests/no_credential_literals.rs` fails `cargo test` on the shapes its scan
contract names.

`scripts/` holds repository guards that the gates run before the build;
`CONTRIBUTING.md` lists each one in the local command sequence.
`crates/xtask` is the repository's own tooling, in Rust, run as
`cargo xtask NAME` and shipped in no release. `cargo xtask demo` builds the
interface and server and launches the seeded demo (`web/demo/run.ts`).
`cargo xtask proof` runs that
sequence as written and leaves a receipt in the ignored `.proof/`;
`.agents/skills/consolebook-proof/` routes changes to it. `cargo xtask drill`
is the scripted [restore drill](restore-drill.md)'s HTTP side: it seeds the
installation the drill loses, collects what an installation holds, and
compares the two. Its tests run it against a live server.

Packet membership and timeline verification tests live in
`tests/trainee_packet/pin_history.rs`; the parent packet test module owns
shared fixtures and archive-editing helpers.

`tests/enrollment_event_schema.rs` covers fresh and upgraded lifecycle-event
storage, retained-history preservation, and fail-closed migration of malformed
legacy rows. ADR 0018 explains the migration 0014 diagnostic and repair boundary.

## Runtime flow

```text
Svelte route -> web/src/lib/api.ts -> /api/* HTTP adapter
             -> domain service -> SQLx -> SQLite constraints and triggers
```

`main.rs` owns the CLI. `serve` resolves the data directory, acquires the serve
lock, opens and migrates SQLite, verifies connection invariants, starts the
backup scheduler, and serves Axum. `http.rs` owns router registration, the
current-user extractor, and error translation. Larger handler groups live in
`programs_http.rs`, `training_http.rs`, `drafts_http.rs`, and `exports_http.rs`.
Policy belongs in services; persisted constraints also have database backstops.
`audit.rs` owns typed audit events; `notices.rs` owns recipient-scoped notices.

`sessions.rs` owns login sessions; `training_sessions.rs` owns periods of
training. Do not infer policy from a role name or a UI guard.

Application-owned write transactions use `storage::write_tx` and await rollback
on refusal through `storage::refuse` (or directly for outcome/optional returns).
Read-only snapshots remain deferred. [ADR 0019](decisions/0019-immediate-write-transactions.md)
owns the transaction discipline and contention limits; `tests/write_transactions.rs`
and its domain child modules own concurrency proof.

`programs.rs` owns policy and transaction orchestration; `programs/content.rs`
owns configuration vocabulary and validation; `programs/persistence.rs` owns
content persistence and caller-transaction inserts. Public imports remain under
`programs`.
`evaluation_drafts.rs` owns draft workflow transitions, record loading, status
derivation, and contributor-event appending. `evaluation_drafts/workspace.rs`
owns the workspace snapshot projection and its response types; public imports
remain under `evaluation_drafts`.

A transaction's presence alone does not prove authorization shares its
snapshot; check where the decision is evaluated. See the
[domain-model qualification](domain-model.md#application-service-invariants).

## Web map

The UI is a client-routed SPA. `web/src/routes/+layout.ts` guards setup and
authentication; `+layout.svelte` owns navigation and shared styling.
`web/src/lib/api/transport.ts` owns shared same-origin requests and typed errors.
`web/src/lib/api.ts` is the compatibility re-export entrypoint. Domain contracts
and calls live in `web/src/lib/api/`: `session.ts` owns authentication and notices,
`installation.ts` setup/backup status, `users.ts` user administration, `programs.ts`
program configuration, `enrollments.ts` lifecycle and assignments, `sessions.ts`
training periods, `drafts.ts` authoring and review, `records.ts` finalized records,
acknowledgments and amendments, `summaries.ts` summary links, `exports.ts` archive
downloads, and `retention.ts` retention. Each uses the shared transport; domain
modules import cross-domain types directly rather than through the barrel.
`web/src/lib/retention/` owns policy editing, hold editing, and authority controls.
`web/src/lib/api/signoffs.ts` owns task-signoff recording, matrix, and history contracts (#49) and
`web/src/lib/signoffs/` its signoff panels (`TaskSignoffsPanel.svelte` and read-only `SignoffHistoryPanel.svelte`).
`web/src/lib/drafts/` owns the draft working copy, its autosave chain, and the
refused-save recovery buffer (#34; ownership boundary of #59).
`web/src/lib/editor/` contains program-authoring components.

`web/e2e/fixtures.ts` supplies each scenario's server, base URL, and setup code.
`server.ts` owns process startup and scratch-data cleanup; `server.spec.ts`
checks startup failures, listener ownership, and shutdown. Keep scenario data
and assertions in their own specs.

`web/demo/seed.ts` fills a fresh installation with an invented training
center through the HTTP API, acting as each person would, so the demo holds
nothing the product would refuse. `demo/run.ts` (`npm run demo`) serves it;
`demo/screenshots.ts` (`npm run screenshots`) regenerates
`docs/screenshots/` from it.

| Route | Ownership |
| --- | --- |
| `/setup`, `/login`, `/reset` | Installation and authentication entry |
| `/` | Capability-sensitive status, notices, administration, session/review queues, installation exports |
| `/programs/**` | Program authoring, comparison, publishing, enrollment |
| `/enrollments/[id]` | Lifecycle, assignments, sessions, summaries, signoffs, exports |
| `/drafts/[id]` | Authoring, review, finalized presentation, acknowledgment, amendments; the draft editing controller, autosave chain, and refused-save recovery buffer live in `web/src/lib/drafts/` (#34) |
| `/records` | Trainee's own timeline, packet downloads, and their own complete task-signoff history |
| `/retention` | Explicit authority, versioned policies, and attributed holds; no disposition execution |

## Local workflow

From the repository root:

```sh
(cd web && npm ci && npm run build)
cargo run -p consolebook-server -- --data-dir ./data serve
```

Open <http://127.0.0.1:7770> on the same machine. For a fresh installation,
use the setup code printed by the server, create invented agency/admin data,
then sign in. Use a separate empty data directory for a disposable preview.
The published preview already occupies port 7770 on its host; choose another
`serve --bind 127.0.0.1:PORT` there.

To look around without entering data, run `cargo xtask demo` from the
repository root (or build both halves and run `npm run demo` in `web/`). It
serves a scratch installation full of invented records on 127.0.0.1:7770 (pass
`--port PORT` or set `CONSOLEBOOK_DEMO_PORT`, 0 for any free one), prints the
accounts, and deletes everything on Ctrl-C.

For live UI editing, run `npm run dev` in `web/` with a local Rust server.
`vite.config.ts` proxies `/api` to port 7770; adjust the target when using a
different local port. Check that target before using the dev UI on a shared
host. `npm run preview` alone serves static files without that API proxy.

`web_assets.rs` uses the build in `web/build/`: release builds embed it;
debug builds read it from disk. A missing build serves the explicit
"interface not embedded" notice. Rebuild web then Rust for release packaging.
Node.js is never required by the deployed binary.

See [CONTRIBUTING.md](../CONTRIBUTING.md#build-and-verification) for the full
verification sequence and browser prerequisites.
`cargo run -p consolebook-server -- --help` lists CLI operations;
`export verify <archive>` reads a file without opening an installation.
