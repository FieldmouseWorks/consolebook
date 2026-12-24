//! Deterministic Typst PDF rendering for finalized evaluation records (#288; ADR 0031).
//!
//! Every PDF is rendered strictly from the stored immutable
//! `record_envelope::Envelope` bytes plus the stored `content_hash` and
//! `chain_hash` — never from mutable user, agency, or program rows. The
//! Typst compiler and bundled fonts are compiled directly into the single
//! `consolebook-server` executable, so rendering requires neither system
//! fonts nor an external `typst` binary.

mod world;

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::OwnedSemaphorePermit;

use crate::audit::{self, EventKind, Subject};
use crate::draft_review::ReviewDecisionKind;
use crate::programs::{RecordType, ScaleKind};
use crate::record_envelope::{
    self, AttributionEvent, ContributorEventKind, DailyReports, Envelope, Rating, ReviewDecision,
    Session,
};
use crate::{canonical, draft_access, evaluation_drafts, export_verify, storage, zip_container};

/// The stored fingerprints that identify one finalized record version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordFingerprints {
    pub content_hash: String,
    pub chain_hash: String,
}

/// One rendered PDF document alongside its page count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedDocument {
    pub bytes: Vec<u8>,
    pub page_count: usize,
}

/// One rendered PDF ready for HTTP download or file output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPdf {
    pub file_name: String,
    pub bytes: Vec<u8>,
    pub page_count: usize,
}

/// Typed refusals when rendering a record version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfRefusal {
    NoSuchRecord,
    NoSuchVersion,
    DisposedRecord,
    CapabilityRequired,
    /// One or more characters in the record envelope fall outside the bundled
    /// PDF font coverage; rendering fails closed rather than emitting missing-
    /// glyph placeholders.
    UnsupportedContent(Vec<char>),
}

/// Renders one finalized record envelope into deterministic PDF bytes and its
/// rendered page count.
pub fn render_envelope_detailed(
    envelope: &Envelope,
    fingerprints: &RecordFingerprints,
) -> Result<std::result::Result<RenderedDocument, Vec<char>>> {
    let payload = build_payload(envelope, fingerprints)?;
    let uncovered = payload.uncovered_chars();
    if !uncovered.is_empty() {
        return Ok(Err(uncovered));
    }
    let data_json = serde_json::to_vec(&payload).context("serializing PDF render payload")?;
    let compiled = world::compile_pdf(
        data_json,
        envelope.finalization.finalized_at,
        &fingerprints.content_hash,
    )?;
    Ok(Ok(RenderedDocument {
        bytes: compiled.bytes,
        page_count: compiled.page_count,
    }))
}

/// Renders one finalized record envelope into deterministic PDF bytes.
pub fn render_envelope(
    envelope: &Envelope,
    fingerprints: &RecordFingerprints,
) -> Result<std::result::Result<Vec<u8>, Vec<char>>> {
    Ok(render_envelope_detailed(envelope, fingerprints)?.map(|doc| doc.bytes))
}

/// Authorizes, audits, and renders one stored finalized record version for
/// `actor_user_id`.
///
/// Uses the domain read boundary (`draft_access::may_read`), verifies stored
/// canonical bytes against both `content_hash` and `chain_hash` as well as
/// envelope identity, records a `record_exported` audit event, and renders
/// solely from the stored immutable envelope.
pub async fn render_version(
    pool: &SqlitePool,
    actor_user_id: i64,
    record_id: i64,
    version_number: i64,
) -> Result<std::result::Result<RenderedPdf, PdfRefusal>> {
    render_version_with_permit(pool, actor_user_id, record_id, version_number, None).await
}

/// Same as [`render_version`], transferring ownership of an HTTP admission
/// `permit` into the blocking Typst compile task so a disconnected client
/// never releases the slot while rendering is still in progress.
pub async fn render_version_with_permit(
    pool: &SqlitePool,
    actor_user_id: i64,
    record_id: i64,
    version_number: i64,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<std::result::Result<RenderedPdf, PdfRefusal>> {
    let mut conn = pool.acquire().await.context("acquiring connection")?;
    if let Some(record) = evaluation_drafts::load_record(&mut conn, record_id).await? {
        drop(conn);
        if !draft_access::may_read(pool, actor_user_id, &record).await? {
            return Ok(Err(PdfRefusal::CapabilityRequired));
        }
        let version: Option<(Vec<u8>, String, String)> = sqlx::query_as(
            "SELECT canonical_bytes, content_hash, chain_hash
             FROM evaluation_version
             WHERE evaluation_record_id = ?1 AND version_number = ?2",
        )
        .bind(record_id)
        .bind(version_number)
        .fetch_optional(pool)
        .await
        .context("reading finalized version for PDF render")?;
        let Some((canonical_bytes, content_hash, chain_hash)) = version else {
            return Ok(Err(PdfRefusal::NoSuchVersion));
        };
        let envelope = verify_stored_version(
            record_id,
            version_number,
            &canonical_bytes,
            &content_hash,
            &chain_hash,
        )?;
        let fingerprints = RecordFingerprints {
            content_hash,
            chain_hash,
        };
        let trainee_id: i64 = sqlx::query_scalar("SELECT user_id FROM enrollment WHERE id = ?1")
            .bind(record.enrollment_id)
            .fetch_one(pool)
            .await
            .context("reading enrollment trainee for PDF audit")?;

        let rendered = tokio::task::spawn_blocking(move || {
            let _held_permit = permit;
            render_envelope_detailed(&envelope, &fingerprints)
        })
        .await
        .context("PDF render task panicked")??;
        let doc = match rendered {
            Ok(doc) => doc,
            Err(missing) => return Ok(Err(PdfRefusal::UnsupportedContent(missing))),
        };

        let mut tx = storage::write_tx(pool)
            .await
            .context("beginning PDF export audit write")?;
        audit::record_for_subject(
            &mut *tx,
            EventKind::RecordExported,
            Some(actor_user_id),
            Some(trainee_id),
            Subject::Record(record_id),
        )
        .await?;
        tx.commit().await.context("committing PDF export audit")?;

        return Ok(Ok(RenderedPdf {
            file_name: pdf_file_name(record_id, version_number),
            bytes: doc.bytes,
            page_count: doc.page_count,
        }));
    }

    let disposed: Option<(i64, i64)> = sqlx::query_as(
        "SELECT enrollment_id, version_count
         FROM disposition_event
         WHERE evaluation_record_id = ?1",
    )
    .bind(record_id)
    .fetch_optional(&mut *conn)
    .await
    .context("checking disposition event for record PDF")?;
    drop(conn);
    let Some((enrollment_id, version_count)) = disposed else {
        return Ok(Err(PdfRefusal::NoSuchRecord));
    };
    if !draft_access::may_read_disposed_record(pool, actor_user_id, enrollment_id).await? {
        // Never disclose the existence of a disposed record to an unauthorized
        // caller: match the absent-record response.
        return Ok(Err(PdfRefusal::NoSuchRecord));
    }
    if version_number < 1 || version_number > version_count {
        return Ok(Err(PdfRefusal::NoSuchVersion));
    }
    Ok(Err(PdfRefusal::DisposedRecord))
}

fn verify_stored_version(
    record_id: i64,
    version_number: i64,
    canonical_bytes: &[u8],
    content_hash: &str,
    chain_hash: &str,
) -> Result<Envelope> {
    let computed_content = canonical::content_hash_hex(canonical_bytes);
    if computed_content != content_hash {
        bail!(
            "stored canonical bytes for record {record_id} v{version_number} do not match content_hash"
        );
    }
    let envelope = record_envelope::parse(canonical_bytes)
        .with_context(|| format!("parsing envelope for record {record_id} v{version_number}"))?;
    if envelope.record.id != record_id || envelope.record.version_number != version_number {
        bail!(
            "stored envelope identity (record {} v{}) does not match requested record {record_id} v{version_number}",
            envelope.record.id,
            envelope.record.version_number
        );
    }
    let computed_chain = canonical::chain_hash_hex(
        envelope.record.predecessor_content_hash.as_deref(),
        canonical_bytes,
    )
    .with_context(|| format!("computing chain_hash for record {record_id} v{version_number}"))?;
    if computed_chain != chain_hash {
        bail!(
            "stored canonical bytes for record {record_id} v{version_number} do not match chain_hash"
        );
    }
    Ok(envelope)
}

#[derive(Debug, Deserialize)]
struct ArchiveManifestUnit {
    record_id: i64,
    version_number: i64,
    content_hash: String,
    chain_hash: String,
    path: String,
}

#[derive(Debug, Deserialize)]
struct ArchiveManifestUnits {
    #[serde(default)]
    units: Vec<ArchiveManifestUnit>,
}

/// Verifies an offline export or trainee-packet archive in memory and renders
/// one deterministic PDF per retained record version into `output_dir`.
///
/// The archive bytes are read once and never reopened by pathname, preventing
/// TOCTOU replacement between verification and rendering.
pub fn render_archive_pdfs(archive_path: &Path, output_dir: &Path) -> Result<Vec<PathBuf>> {
    let raw = fs::read(archive_path)
        .with_context(|| format!("reading archive {}", archive_path.display()))?;
    let report = export_verify::verify_archive(&raw);
    if !report.verified() {
        let mut problems: Vec<String> = report.findings.iter().map(ToString::to_string).collect();
        for unit in &report.units {
            for finding in &unit.findings {
                problems.push(format!("{}: {finding}", unit.path));
            }
        }
        bail!(
            "refusing to render PDFs from unverified archive {}: {}",
            archive_path.display(),
            problems.join("; ")
        );
    }

    let mut zip =
        zip_container::Archive::new(Cursor::new(raw.as_slice())).context("reading archive ZIP")?;
    let manifest_bytes = zip_container::read_entry(&mut zip, "manifest.json")
        .map_err(|detail| anyhow::anyhow!("reading manifest.json from archive: {detail}"))?
        .context("archive is missing manifest.json")?;
    let manifest: ArchiveManifestUnits =
        serde_json::from_slice(&manifest_bytes).context("reading manifest units")?;
    if manifest.units.is_empty() {
        bail!(
            "archive {} holds no retained record versions to render",
            archive_path.display()
        );
    }

    fs::create_dir_all(output_dir)
        .with_context(|| format!("creating output directory {}", output_dir.display()))?;

    let mut written = Vec::with_capacity(manifest.units.len());
    for unit in &manifest.units {
        let record_entry = format!("{}/{}", unit.path, crate::record_export::RECORD_FILE);
        let canonical_bytes = zip_container::read_entry(&mut zip, &record_entry)
            .map_err(|detail| anyhow::anyhow!("reading {record_entry} from archive: {detail}"))?
            .with_context(|| format!("archive is missing {record_entry}"))?;
        let envelope = verify_stored_version(
            unit.record_id,
            unit.version_number,
            &canonical_bytes,
            &unit.content_hash,
            &unit.chain_hash,
        )?;
        let fingerprints = RecordFingerprints {
            content_hash: unit.content_hash.clone(),
            chain_hash: unit.chain_hash.clone(),
        };
        let pdf_bytes = match render_envelope(&envelope, &fingerprints)? {
            Ok(bytes) => bytes,
            Err(missing) => bail!(
                "record {} v{} contains characters outside bundled PDF font coverage ({}); use the structured export archive instead",
                unit.record_id,
                unit.version_number,
                format_missing_chars(&missing)
            ),
        };
        let out_path = output_dir.join(pdf_file_name(unit.record_id, unit.version_number));
        fs::write(&out_path, &pdf_bytes)
            .with_context(|| format!("writing {}", out_path.display()))?;
        written.push(out_path);
    }
    Ok(written)
}

/// Formats missing Unicode scalar values as `U+XXXX` codepoints for operator
/// error messages without logging record prose.
#[must_use]
pub fn format_missing_chars(chars: &[char]) -> String {
    chars
        .iter()
        .take(8)
        .map(|c| format!("U+{:04X}", u32::from(*c)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Canonical download file name for one rendered record version.
#[must_use]
pub fn pdf_file_name(record_id: i64, version_number: i64) -> String {
    format!("consolebook-record-{record_id}-v{version_number}.pdf")
}

// ------------------------------------------------------------------ payload

#[derive(Debug, Serialize)]
struct RenderPayload {
    document_title: String,
    instance: String,
    canonicalization: String,
    record: RecordSection,
    program: ProgramSection,
    form: FormSection,
    trainee: TraineeSection,
    sessions: Vec<SessionRow>,
    rating_groups: Vec<RatingGroup>,
    narratives: Vec<NarrativeRow>,
    daily_reports: Vec<DailyReportRow>,
    review: Vec<ReviewRow>,
    attribution: Vec<AttributionRow>,
    finalization: FinalizationSection,
    fingerprints: FingerprintsSection,
}

impl RenderPayload {
    fn uncovered_chars(&self) -> Vec<char> {
        let mut texts: Vec<&str> = vec![
            &self.document_title,
            &self.instance,
            &self.canonicalization,
            &self.record.predecessor_content_hash,
            &self.program.name,
            &self.program.label,
            &self.form.name,
            &self.form.instructions,
            self.form.record_type_label,
            &self.trainee.display_name,
            &self.trainee.username,
            &self.trainee.employee_id,
            &self.trainee.title,
            &self.finalization.finalized_at_utc,
            &self.finalization.finalized_by,
            &self.finalization.policy_summary,
            &self.fingerprints.content_hash,
            &self.fingerprints.chain_hash,
        ];
        for s in &self.sessions {
            texts.extend([
                s.business_date.as_str(),
                s.local_window.as_str(),
                s.timezone.as_str(),
                s.phase_label.as_str(),
                s.trainers.as_str(),
                s.disposition.as_str(),
            ]);
        }
        for group in &self.rating_groups {
            texts.push(&group.category);
            for r in &group.ratings {
                texts.extend([
                    r.competency_name.as_str(),
                    r.competency_description.as_str(),
                    r.tasks_summary.as_str(),
                    r.rating_display.as_str(),
                    r.scale_summary.as_str(),
                ]);
                for m in &r.modifiers {
                    texts.extend([m.code.as_str(), m.label.as_str()]);
                }
            }
        }
        for n in &self.narratives {
            texts.extend([n.prompt.as_str(), n.text.as_str()]);
        }
        for d in &self.daily_reports {
            texts.push(&d.content_hash);
        }
        for rv in &self.review {
            texts.extend([
                rv.decision,
                rv.reviewer.as_str(),
                rv.decided_at_utc.as_str(),
                rv.comment.as_str(),
            ]);
        }
        for ev in &self.attribution {
            texts.extend([
                ev.kind,
                ev.actor.as_str(),
                ev.to.as_str(),
                ev.recorded_at_utc.as_str(),
            ]);
        }
        world::find_uncovered_chars(texts)
    }
}

#[derive(Debug, Serialize)]
struct RecordSection {
    id: i64,
    version_number: i64,
    record_schema: i64,
    predecessor_content_hash: String,
}

#[derive(Debug, Serialize)]
struct ProgramSection {
    name: String,
    version_number: i64,
    label: String,
}

#[derive(Debug, Serialize)]
struct FormSection {
    name: String,
    instructions: String,
    record_type_label: &'static str,
}

#[derive(Debug, Serialize)]
struct TraineeSection {
    display_name: String,
    username: String,
    employee_id: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct SessionRow {
    business_date: String,
    local_window: String,
    timezone: String,
    phase_label: String,
    trainers: String,
    disposition: String,
}

#[derive(Debug, Serialize)]
struct RatingGroup {
    category: String,
    ratings: Vec<RatingRow>,
}

#[derive(Debug, Serialize)]
struct RatingRow {
    competency_name: String,
    competency_description: String,
    tasks_summary: String,
    rating_display: String,
    scale_summary: String,
    modifiers: Vec<ModifierRow>,
}

#[derive(Debug, Serialize)]
struct ModifierRow {
    code: String,
    label: String,
}

#[derive(Debug, Serialize)]
struct NarrativeRow {
    prompt: String,
    required: bool,
    text: String,
}

#[derive(Debug, Serialize)]
struct DailyReportRow {
    record_id: i64,
    version_number: i64,
    content_hash: String,
}

#[derive(Debug, Serialize)]
struct ReviewRow {
    decision: &'static str,
    reviewer: String,
    decided_at_utc: String,
    comment: String,
}

#[derive(Debug, Serialize)]
struct AttributionRow {
    kind: &'static str,
    actor: String,
    to: String,
    recorded_at_utc: String,
}

#[derive(Debug, Serialize)]
struct FinalizationSection {
    finalized_at_utc: String,
    finalized_by: String,
    policy_summary: String,
}

#[derive(Debug, Serialize)]
struct FingerprintsSection {
    content_hash: String,
    content_hash_short: String,
    chain_hash: String,
}

fn build_payload(envelope: &Envelope, fingerprints: &RecordFingerprints) -> Result<RenderPayload> {
    let document_title = format!(
        "{} — {} (Record #{} v{})",
        envelope.form.name,
        envelope.trainee.display_name,
        envelope.record.id,
        envelope.record.version_number,
    );
    let daily_reports = match &envelope.daily_reports {
        DailyReports::Absent => Vec::new(),
        DailyReports::Present(items) => items
            .iter()
            .map(|d| DailyReportRow {
                record_id: d.record_id,
                version_number: d.version_number,
                content_hash: d.content_hash.clone(),
            })
            .collect(),
    };
    Ok(RenderPayload {
        document_title,
        instance: envelope.instance.clone(),
        canonicalization: envelope.canonicalization.clone(),
        record: RecordSection {
            id: envelope.record.id,
            version_number: envelope.record.version_number,
            record_schema: envelope.record.record_schema,
            predecessor_content_hash: envelope
                .record
                .predecessor_content_hash
                .clone()
                .unwrap_or_default(),
        },
        program: ProgramSection {
            name: envelope.program.name.clone(),
            version_number: envelope.program.version_number,
            label: envelope.program.label.clone(),
        },
        form: FormSection {
            name: envelope.form.name.clone(),
            instructions: envelope.form.instructions.clone(),
            record_type_label: record_type_label(envelope.form.record_type),
        },
        trainee: TraineeSection {
            display_name: envelope.trainee.display_name.clone(),
            username: envelope.trainee.username.clone(),
            employee_id: envelope.trainee.employee_id.clone(),
            title: envelope.trainee.title.clone(),
        },
        sessions: envelope.sessions.iter().map(format_session).collect(),
        rating_groups: group_ratings(&envelope.content.ratings),
        narratives: envelope
            .content
            .narratives
            .iter()
            .map(|n| NarrativeRow {
                prompt: n.prompt.clone(),
                required: n.required,
                text: n.text.clone().unwrap_or_default(),
            })
            .collect(),
        daily_reports,
        review: envelope
            .review
            .iter()
            .map(format_review)
            .collect::<Result<Vec<_>>>()?,
        attribution: envelope
            .attribution
            .iter()
            .map(format_attribution)
            .collect::<Result<Vec<_>>>()?,
        finalization: FinalizationSection {
            finalized_at_utc: format_utc(envelope.finalization.finalized_at)?,
            finalized_by: format_user(
                &envelope.finalization.finalized_by.display_name,
                &envelope.finalization.finalized_by.username,
            ),
            policy_summary: format_policy_summary(&envelope.finalization.policy),
        },
        fingerprints: FingerprintsSection {
            content_hash: fingerprints.content_hash.clone(),
            content_hash_short: fingerprints.content_hash.chars().take(12).collect(),
            chain_hash: fingerprints.chain_hash.clone(),
        },
    })
}

fn record_type_label(kind: RecordType) -> &'static str {
    match kind {
        RecordType::DailyReport => "Daily Observation Report",
        RecordType::WeeklySummary => "Weekly Summary",
        RecordType::PhaseEvaluation => "Phase Evaluation",
    }
}

fn format_policy_summary(policy: &record_envelope::Policy) -> String {
    let mut parts = Vec::new();
    if policy.ratings_complete {
        parts.push("ratings complete");
    }
    if policy.required_narratives {
        parts.push("required narratives complete");
    }
    if policy.review_approved {
        parts.push("review approved");
    }
    if parts.is_empty() {
        "none recorded".to_owned()
    } else {
        parts.join(" · ")
    }
}

fn format_session(session: &Session) -> SessionRow {
    let local_window = match &session.local_end {
        Some(end) => {
            if let (Some((start_date, start_time)), Some((end_date, end_time))) =
                (session.local_start.split_once('T'), end.split_once('T'))
                && start_date == session.business_date
                && end_date == session.business_date
            {
                format!("{start_time} – {end_time}")
            } else {
                format!("{} – {end}", session.local_start)
            }
        }
        None => format!("{} – open", session.local_start),
    };
    let phase_label = match &session.phase {
        Some(p) => {
            let prefix = format!("Phase {}", p.presentation_number);
            if p.name.starts_with(&prefix) {
                p.name.clone()
            } else {
                format!("{prefix}: {}", p.name)
            }
        }
        None => "—".to_owned(),
    };
    let trainers = if session.trainers.is_empty() {
        "—".to_owned()
    } else {
        session
            .trainers
            .iter()
            .map(|t| t.display_name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    SessionRow {
        business_date: session.business_date.clone(),
        local_window,
        timezone: session.timezone.clone(),
        phase_label,
        trainers,
        disposition: session
            .disposition
            .clone()
            .unwrap_or_else(|| "—".to_owned()),
    }
}

fn group_ratings(ratings: &[Rating]) -> Vec<RatingGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<RatingRow>> = BTreeMap::new();
    for rating in ratings {
        let category = rating.competency.category.clone();
        if !grouped.contains_key(&category) {
            order.push(category.clone());
        }
        grouped
            .entry(category)
            .or_default()
            .push(format_rating(rating));
    }
    order
        .into_iter()
        .filter_map(|category| {
            grouped.remove(&category).map(|rows| RatingGroup {
                category,
                ratings: rows,
            })
        })
        .collect()
}

fn format_rating(rating: &Rating) -> RatingRow {
    let rating_display = if rating.not_observed {
        "Not Observed".to_owned()
    } else if let Some(val) = rating.value {
        match rating.scale.anchors.iter().find(|a| a.value == val) {
            Some(anchor) => format!("{val} — {}", anchor.label),
            None => val.to_string(),
        }
    } else {
        "—".to_owned()
    };

    let scale_summary = match (
        rating.scale.kind,
        rating.scale.min_value,
        rating.scale.max_value,
    ) {
        (ScaleKind::AnchoredNumeric, Some(min), Some(max)) => {
            format!("{} ({min}–{max})", rating.scale.name)
        }
        _ => rating.scale.name.clone(),
    };

    let modifiers = rating
        .modifiers
        .iter()
        .map(|m| ModifierRow {
            code: m.code.clone(),
            label: m.label.clone(),
        })
        .collect();

    RatingRow {
        competency_name: rating.competency.name.clone(),
        competency_description: rating.competency.description.clone(),
        tasks_summary: rating.competency.tasks.join("; "),
        rating_display,
        scale_summary,
        modifiers,
    }
}

fn format_review(rv: &ReviewDecision) -> Result<ReviewRow> {
    let decision = match rv.decision {
        ReviewDecisionKind::Approved => "Approved",
        ReviewDecisionKind::ChangesRequested => "Changes requested",
        ReviewDecisionKind::Returned => "Returned",
    };
    Ok(ReviewRow {
        decision,
        reviewer: format_user(&rv.reviewer.display_name, &rv.reviewer.username),
        decided_at_utc: format_utc(rv.decided_at)?,
        comment: rv.comment.clone(),
    })
}

fn format_attribution(ev: &AttributionEvent) -> Result<AttributionRow> {
    let kind = match ev.kind {
        ContributorEventKind::Created => "Created",
        ContributorEventKind::Contributed => "Contributed",
        ContributorEventKind::OwnershipTransferred => "Ownership transferred",
        ContributorEventKind::SubmittedForReview => "Submitted for review",
        ContributorEventKind::ReviewDecided => "Review decided",
    };
    Ok(AttributionRow {
        kind,
        actor: format_user(&ev.actor.display_name, &ev.actor.username),
        to: ev
            .to
            .as_ref()
            .map(|u| format_user(&u.display_name, &u.username))
            .unwrap_or_default(),
        recorded_at_utc: format_utc(ev.recorded_at)?,
    })
}

fn format_user(display_name: &str, username: &str) -> String {
    format!("{display_name} (@{username})")
}

fn format_utc(unix_seconds: i64) -> Result<String> {
    let dt = OffsetDateTime::from_unix_timestamp(unix_seconds)
        .with_context(|| format!("invalid unix timestamp {unix_seconds}"))?;
    dt.format(&Rfc3339)
        .with_context(|| format!("formatting unix timestamp {unix_seconds}"))
}
