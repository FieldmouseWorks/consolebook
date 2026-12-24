//! Deterministic Typst PDF rendering for finalized evaluation records (#288).
//!
//! Every PDF is rendered strictly from the stored immutable
//! `record_envelope::Envelope` bytes plus the stored `content_hash` and
//! `chain_hash` — never from mutable user, agency, or program rows. The
//! Typst compiler and bundled fonts are compiled directly into the single
//! `consolebook-server` executable, so rendering requires neither system
//! fonts nor an external `typst` binary.

mod world;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zip::ZipArchive;

use crate::draft_review::ReviewDecisionKind;
use crate::programs::{RecordType, ScaleKind};
use crate::record_envelope::{
    self, AttributionEvent, ContributorEventKind, DailyReports, Envelope, Rating, ReviewDecision,
    Session,
};
use crate::{canonical, draft_access, evaluation_drafts, export_verify};

/// The stored fingerprints that identify one finalized record version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordFingerprints {
    pub content_hash: String,
    pub chain_hash: String,
}

/// One rendered PDF ready for HTTP download or file output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPdf {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

/// Typed refusals when rendering a record version from the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfRefusal {
    NoSuchRecord,
    NoSuchVersion,
    DisposedRecord,
    CapabilityRequired,
}

/// Renders one finalized record envelope into deterministic PDF bytes.
pub fn render_envelope(envelope: &Envelope, fingerprints: &RecordFingerprints) -> Result<Vec<u8>> {
    let payload = build_payload(envelope, fingerprints)?;
    let data_json = serde_json::to_vec(&payload).context("serializing PDF render payload")?;
    world::compile_pdf(
        data_json,
        envelope.finalization.finalized_at,
        &fingerprints.content_hash,
    )
}

/// Authorizes and renders one stored finalized record version for `actor_user_id`.
///
/// Uses the domain read boundary (`draft_access::may_read`) and reads solely
/// from `evaluation_version.canonical_bytes`, `content_hash`, and `chain_hash`.
pub async fn render_version(
    pool: &SqlitePool,
    actor_user_id: i64,
    record_id: i64,
    version_number: i64,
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
        let computed = canonical::content_hash_hex(&canonical_bytes);
        if computed != content_hash {
            bail!(
                "stored canonical bytes for record {record_id} v{version_number} do not match content_hash"
            );
        }
        let envelope = record_envelope::parse(&canonical_bytes).with_context(|| {
            format!("parsing envelope for record {record_id} v{version_number}")
        })?;
        let fingerprints = RecordFingerprints {
            content_hash,
            chain_hash,
        };
        let bytes = tokio::task::spawn_blocking(move || render_envelope(&envelope, &fingerprints))
            .await
            .context("PDF render task panicked")??;
        return Ok(Ok(RenderedPdf {
            file_name: pdf_file_name(record_id, version_number),
            bytes,
        }));
    }

    let disposed_enrollment: Option<i64> = sqlx::query_scalar(
        "SELECT enrollment_id FROM disposition_event WHERE evaluation_record_id = ?1",
    )
    .bind(record_id)
    .fetch_optional(&mut *conn)
    .await
    .context("checking disposition event for record PDF")?;
    drop(conn);
    let Some(enrollment_id) = disposed_enrollment else {
        return Ok(Err(PdfRefusal::NoSuchRecord));
    };
    if !draft_access::may_read_disposed_record(pool, actor_user_id, enrollment_id).await? {
        return Ok(Err(PdfRefusal::CapabilityRequired));
    }
    Ok(Err(PdfRefusal::DisposedRecord))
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

/// Verifies an offline export or trainee-packet archive and renders one
/// deterministic PDF per retained record version into `output_dir`.
pub fn render_archive_pdfs(archive_path: &Path, output_dir: &Path) -> Result<Vec<PathBuf>> {
    let raw = fs::read(archive_path)
        .with_context(|| format!("reading archive {}", archive_path.display()))?;
    let report = export_verify::verify_archive(&raw);
    if !report.verified() {
        let problems = report
            .findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        bail!(
            "refusing to render PDFs from unverified archive {}: {problems}",
            archive_path.display()
        );
    }

    let file = File::open(archive_path)
        .with_context(|| format!("opening archive {}", archive_path.display()))?;
    let mut zip = ZipArchive::new(file).context("reading archive ZIP")?;

    let manifest_bytes = read_zip_entry(&mut zip, "manifest.json")?;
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
        let canonical_bytes = read_zip_entry(&mut zip, &record_entry)?;
        let envelope = record_envelope::parse(&canonical_bytes).with_context(|| {
            format!(
                "parsing unit record {} v{} ({record_entry})",
                unit.record_id, unit.version_number
            )
        })?;
        let fingerprints = RecordFingerprints {
            content_hash: unit.content_hash.clone(),
            chain_hash: unit.chain_hash.clone(),
        };
        let pdf_bytes = render_envelope(&envelope, &fingerprints)?;
        let out_path = output_dir.join(pdf_file_name(unit.record_id, unit.version_number));
        fs::write(&out_path, &pdf_bytes)
            .with_context(|| format!("writing {}", out_path.display()))?;
        written.push(out_path);
    }
    Ok(written)
}

fn read_zip_entry(zip: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip
        .by_name(name)
        .with_context(|| format!("reading {name} from archive"))?;
    let mut out = Vec::new();
    entry
        .read_to_end(&mut out)
        .with_context(|| format!("decompressing {name}"))?;
    Ok(out)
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
