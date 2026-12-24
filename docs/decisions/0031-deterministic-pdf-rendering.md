# ADR 0031: Deterministic PDF Rendering

- **Status:** Accepted
- **Date:** 2026-12-24
- **Context:** ADR 0001 reserves PDF determinism for a dedicated decision; ADR 0011 and ADR 0013 define the immutable finalized record envelopes; ADR 0014 defines authoritative structured exports and export auditing.

## Decision

### 1. Structured records remain authoritative

A PDF is a printable presentation of one finalized `EvaluationVersion`. The stored canonical JSON envelope (`evaluation_version.canonical_bytes`) and its SHA-256 `content_hash` and `chain_hash` remain the sole authoritative record identity. PDF bytes are never treated as canonical identity and never replace structured record exports (`consolebook-server export verify`).

### 2. Pure-envelope rendering, zero mutable lookups

The owning service (`crates/consolebook-server/src/record_pdf.rs`) renders a finalized record version solely from its stored immutable `record_envelope::Envelope` (schemas 1 and 2) plus its stored `content_hash` and `chain_hash`.

- Mutable tables (`user`, `agency`, `program`, etc.) are consulted only for domain authorization (`draft_access::may_read` / `may_read_disposed_record`) and audit subject attribution — never to rewrite historical presentation text.
- Before rendering, stored canonical bytes are verified against `content_hash`, `chain_hash`, the stored `record_schema`, the linked predecessor version's `content_hash`, and the envelope's own `(record.id, record.version_number)`. Corrupted stored rows fail closed without writing an export audit event.
- Supported schemas: record schema 1 (ADR 0011) and record schema 2 (ADR 0013, including `daily_reports` for weekly summaries) across `daily_report`, `weekly_summary`, and `phase_evaluation`.

### 3. Renderer, template, and bundled font identity

PDF rendering runs in-process inside the single static `consolebook-server` executable with no external `typst` binary and no host font discovery:

- **Compiler & exporter:** pinned `typst`, `typst-layout`, and `typst-pdf` crates (0.15.x).
- **Bundled fonts & notices:** `typst-assets` (`fonts` feature), using `Libertinus Serif` for prose/headers and `DejaVu Sans Mono` for identifiers, timestamps, and cryptographic hashes. Upstream third-party font notices (`THIRD_PARTY_NOTICES.txt`) ship in release archives alongside `LICENSE`.
- **Template & overflow safety:** compiled-in `crates/consolebook-server/src/record_pdf/template.typ` reading structured data from an isolated in-memory virtual `/data.json` file (`RecordWorld`), preventing filesystem access and Typst markup injection from user-authored prose. Long unbroken non-whitespace runs receive deterministic zero-width break opportunities (`U+200B`), and post-layout frame checking fails closed if any text run overflows page width.
- **Process cache hygiene:** `typst::comemo::evict(0)` executes on every render exit (including errors) so distinct record contents are never retained across requests or offline batches.

### 4. Glyph coverage fails closed

Because the bundled fonts cover Latin, extended Latin, Greek, Cyrillic, punctuation, and standard symbols (and not CJK or every Unicode script), rendering checks every printable character in the rendered payload against the template's bundled fonts before compilation. If any character lacks a glyph, rendering refuses cleanly (`PdfRefusal::UnsupportedContent`, HTTP `422 unsupported_pdf_content`, CLI error) rather than silently producing missing-glyph boxes. The structured export archive preserves every UTF-8 character verbatim.

### 5. Determinism and upgrade expectations

- **Within one build:** rendering the same finalized record version repeatedly — over HTTP or offline via `consolebook-server export pdf <archive.zip> --output <dir>` — pins PDF `ident` to `content_hash`, creation `timestamp` to `envelope.finalization.finalized_at` (UTC), and `World::today` to that same instant, producing **byte-for-byte identical** tagged PDF output.
- **Across upgrades:** Consolebook does **not** promise cross-version byte-exactness when `typst`, `typst-pdf`, bundled fonts, or `template.typ` are upgraded. Historical readability and fidelity are preserved through the immutable structured envelope and its canonical hashes.

### 6. Delivery, authorization, and auditing

- **HTTP:** `GET /api/drafts/{id}/versions/{number}/pdf` shares `AppState::export_slots` (holding the permit for the full duration of the blocking render), enforces `draft_access::may_read`, and records a `record_exported` audit event on success (never on refusal). Unauthorized callers requesting a disposed record receive `404 no_such_record` (matching an absent record); authorized callers receive `410 disposed_record` for disposed version numbers and `404 no_such_version` outside the disposed range.
- **Offline CLI:** `consolebook-server export pdf <archive.zip> --output <dir>` reads the archive bytes once into memory, verifies them with `export_verify::verify_archive`, and renders every retained unit from that verified in-memory buffer without reopening the path. Refusal errors report content-free finding counts only so malformed record prose is never echoed into logs.

## Consequences

- Agencies can print court-ready, tagged, deterministic DOR and weekly summary PDFs from the single static executable with zero external tools or font packages.
- Offline export archives can be both verified (`export verify`) and rendered to PDFs (`export pdf`) with no running database.
- Records containing scripts outside the bundled fonts fail visibly instead of silently losing text; broader script coverage can be added later by bundling additional redistribution-friendly fallback fonts.
