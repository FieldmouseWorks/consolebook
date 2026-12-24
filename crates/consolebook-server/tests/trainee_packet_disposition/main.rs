//! Disposition-aware trainee packets (v2), legacy v1 compatibility,
//! summary-daily link verification, raw byte leak checks, concurrent
//! disposition coherence, real-server HTTP delivery, and file-only CLI
//! verification (ADR 0030 §10; docs/formats/trainee-packet.md; #64).
//! All agencies, people, schedules, narratives, and reasons are invented.

#[path = "../support/mod.rs"]
mod support;

mod golden;
mod negative;

use std::io::{Cursor, Read, Write};
use std::process::Command;

use axum::body::Body;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE};
use axum::http::{HeaderMap, Request, StatusCode};
use consolebook_server::acknowledgments::{self, TraineeAckKind};
use consolebook_server::backup_copy::BackupSettings;
use consolebook_server::capabilities::{self, RoleBundle};
use consolebook_server::data_dir::DataDir;
use consolebook_server::disposition_evidence::DispositionReasonCode;
use consolebook_server::draft_content::{self, DraftContent, NarrativeEntry, RatingEntry};
use consolebook_server::export_verify::{self, ArchiveContentStatus, ArchiveKind};
use consolebook_server::http::{self, AppState};
use consolebook_server::lifecycle::{self, PhaseEventKind};
use consolebook_server::programs::{
    self, AnchorDef, CompetencyDef, FormCompetencyDef, FormDef, NarrativeDef, PhaseDef, PolicyDef,
    RecordType, ScaleDef, ScaleKind, TaskDef, VersionContent,
};
use consolebook_server::record_export::{ARCHIVE_MANIFEST_PATH, DISPOSITION_EVIDENCE_PATH};
use consolebook_server::retention::{
    self, DispositionExecutionInput, DispositionPreviewInput, PolicyInput, RecordClass,
    RetentionAction, RetentionTrigger,
};
use consolebook_server::task_signoffs::{self, SignoffKind};
use consolebook_server::trainee_packet::{
    self, AcknowledgmentDoc, AmendmentDoc, PACKET_FORMAT_VERSION, PacketManifest, SignoffDoc,
};
use consolebook_server::training_sessions::{self, Disposition, SessionInput};
use consolebook_server::{
    amendments, assignments, canonical, enrollments, evaluation_drafts, finalization, secrets,
    setup, storage, summaries, users,
};
use http_body_util::BodyExt;
use sqlx::SqlitePool;
use tower::ServiceExt;
use zip::write::{SimpleFileOptions, ZipWriter};

pub(crate) const SECONDS_PER_DAY: i64 = 86_400;
pub(crate) const EXPORTED_AT: i64 = 1_800_000_000;

const OPEN_POLICY: PolicyDef = PolicyDef {
    review_approved: false,
    required_narratives: false,
    ratings_complete: false,
};

pub(crate) struct PacketDispFixture {
    pub _tmp: tempfile::TempDir,
    pub data_dir: DataDir,
    pub pool: SqlitePool,
    pub admin_id: i64,
    pub executor_id: i64,
    pub trainer_id: i64,
    pub trainee_id: i64,
    pub enrollment_id: i64,
    pub other_enrollment_id: i64,
    pub phase_id: i64,
    pub task_id: i64,
    pub daily_form_id: i64,
    pub summary_form_id: i64,
    pub form_comp_id: i64,
    pub form_narr_id: i64,
    pub summary_narr_id: i64,
}

impl PacketDispFixture {
    #[allow(clippy::too_many_lines)]
    pub async fn new() -> Self {
        let tmp = tempfile::tempdir().expect("scratch");
        let data_dir = DataDir::new(tmp.path().join("data"));
        data_dir.ensure_layout().expect("layout");
        let pool = storage::open(&data_dir.database()).await.expect("open");
        let code = setup::issue_setup_code(&pool)
            .await
            .expect("issue")
            .expect("uninitialized")
            .0;
        let admin_id = setup::initialize(
            &pool,
            &code.raw,
            "Cedar Ridge Communications",
            "avery.admin",
            "Avery Admin",
            support::password(),
        )
        .await
        .expect("init")
        .expect("accepted");

        let mut tx = storage::write_tx(&pool).await.expect("seed users");
        let hash = secrets::hash_password(support::password()).expect("hash");
        let mut ids = Vec::new();
        for (username, display_name, bundle) in [
            ("casey.executor", "Casey Executor", RoleBundle::Coordinator),
            ("jordan.trainer", "Jordan Trainer", RoleBundle::Trainer),
            ("robin.outsider", "Robin Outsider", RoleBundle::Trainer),
            ("taylor.trainee", "Taylor Trainee", RoleBundle::Trainee),
            ("morgan.trainee", "Morgan Trainee", RoleBundle::Trainee),
        ] {
            let id = users::create(&mut tx, username, display_name, "", "", &hash)
                .await
                .expect("user");
            capabilities::grant_bundle(&mut tx, id, bundle.capabilities(), Some(admin_id))
                .await
                .expect("bundle");
            ids.push(id);
        }
        tx.commit().await.expect("commit users");
        let [
            executor_id,
            instructor_id,
            _outsider_id,
            trainee_id,
            other_trainee_id,
        ] = ids[..]
        else {
            unreachable!()
        };

        retention::set_authority(
            &pool,
            admin_id,
            admin_id,
            true,
            "Invented retention authority grant.",
        )
        .await
        .expect("call")
        .expect("granted");
        retention::set_disposition_authority(
            &pool,
            admin_id,
            executor_id,
            true,
            "Invented disposition execution authority grant.",
        )
        .await
        .expect("call")
        .expect("granted");

        let content = VersionContent {
            name: "Cedar Ridge CTO Program".into(),
            label: "2026 rev A".into(),
            description: "Invented program for trainee packet disposition tests.".into(),
            phases: vec![PhaseDef {
                name: "Phase One".into(),
                description: "Call receiving.".into(),
                presentation_number: 1,
            }],
            phase_transitions: vec![],
            competencies: vec![CompetencyDef {
                category: "Call processing".into(),
                name: "Call Interrogation".into(),
                description: "Obtains and verifies location and callback.".into(),
                tasks: vec![TaskDef {
                    prompt: "Verifies location and callback on every invented call.".into(),
                    citations: vec![],
                }],
                citations: vec![],
            }],
            rating_scales: vec![ScaleDef {
                name: "Standard 1-7".into(),
                kind: ScaleKind::AnchoredNumeric,
                min_value: Some(1),
                max_value: Some(7),
                anchors: vec![AnchorDef {
                    value: 4,
                    label: "Meets standards".into(),
                    definition: "Consistent performance.".into(),
                }],
            }],
            rating_modifiers: vec![],
            evaluation_forms: vec![
                FormDef {
                    record_type: RecordType::DailyReport,
                    name: "Daily Observation Report".into(),
                    instructions: "Rate observed performance.".into(),
                    competencies: vec![FormCompetencyDef {
                        competency: "Call Interrogation".into(),
                        rating_scale: "Standard 1-7".into(),
                    }],
                    narratives: vec![NarrativeDef {
                        prompt: "Shift narrative.".into(),
                        required: false,
                    }],
                },
                FormDef {
                    record_type: RecordType::WeeklySummary,
                    name: "Weekly Summary".into(),
                    instructions: "Summarize linked daily reports.".into(),
                    competencies: vec![],
                    narratives: vec![NarrativeDef {
                        prompt: "Weekly progress.".into(),
                        required: false,
                    }],
                },
            ],
            citations: vec![],
            finalization_policy: OPEN_POLICY,
        };
        let program_id = programs::create_program(&pool, admin_id, &content.name)
            .await
            .expect("program")
            .expect("ok");
        let version_id = programs::create_version(&pool, admin_id, program_id, &content)
            .await
            .expect("version")
            .expect("ok");
        programs::publish_version(&pool, admin_id, version_id)
            .await
            .expect("publish")
            .expect("ok");

        let enrollment_id = enrollments::enroll(&pool, admin_id, version_id, trainee_id)
            .await
            .expect("enroll")
            .expect("ok");
        let other_enrollment_id =
            enrollments::enroll(&pool, admin_id, version_id, other_trainee_id)
                .await
                .expect("enroll other")
                .expect("ok");
        assignments::create(&pool, admin_id, enrollment_id, instructor_id)
            .await
            .expect("assign")
            .expect("ok");

        let phase_id: i64 =
            sqlx::query_scalar("SELECT id FROM phase WHERE program_version_id = ?1")
                .bind(version_id)
                .fetch_one(&pool)
                .await
                .expect("phase");
        let task_id: i64 = sqlx::query_scalar("SELECT id FROM task WHERE program_version_id = ?1")
            .bind(version_id)
            .fetch_one(&pool)
            .await
            .expect("task");
        lifecycle::record_phase_event(
            &pool,
            executor_id,
            enrollment_id,
            PhaseEventKind::Advance,
            Some(phase_id),
            None,
            "Entering Phase One.",
        )
        .await
        .expect("phase event")
        .expect("ok");
        task_signoffs::record(
            &pool,
            executor_id,
            enrollment_id,
            task_id,
            SignoffKind::Observed,
            "",
        )
        .await
        .expect("signoff")
        .expect("ok");

        let daily_form_id: i64 = sqlx::query_scalar(
            "SELECT id FROM evaluation_form WHERE program_version_id = ?1 AND record_type = 'daily_report'",
        )
        .bind(version_id)
        .fetch_one(&pool)
        .await
        .expect("daily form");
        let summary_form_id: i64 = sqlx::query_scalar(
            "SELECT id FROM evaluation_form WHERE program_version_id = ?1 AND record_type = 'weekly_summary'",
        )
        .bind(version_id)
        .fetch_one(&pool)
        .await
        .expect("summary form");
        let form_comp_id: i64 =
            sqlx::query_scalar("SELECT id FROM form_competency WHERE evaluation_form_id = ?1")
                .bind(daily_form_id)
                .fetch_one(&pool)
                .await
                .expect("form_comp");
        let form_narr_id: i64 =
            sqlx::query_scalar("SELECT id FROM form_narrative WHERE evaluation_form_id = ?1")
                .bind(daily_form_id)
                .fetch_one(&pool)
                .await
                .expect("form_narr");
        let summary_narr_id: i64 =
            sqlx::query_scalar("SELECT id FROM form_narrative WHERE evaluation_form_id = ?1")
                .bind(summary_form_id)
                .fetch_one(&pool)
                .await
                .expect("summary_narr");

        Self {
            _tmp: tmp,
            data_dir,
            pool,
            admin_id,
            executor_id,
            trainer_id: instructor_id,
            trainee_id,
            enrollment_id,
            other_enrollment_id,
            phase_id,
            task_id,
            daily_form_id,
            summary_form_id,
            form_comp_id,
            form_narr_id,
            summary_narr_id,
        }
    }

    pub fn backups(&self) -> BackupSettings {
        BackupSettings {
            data_dir: self.data_dir.clone(),
            interval_hours: 24,
            keep: 14,
            copy_dir: None,
        }
    }

    pub async fn set_destroy_policies(&self) -> (i64, i64) {
        let daily_policy_id = retention::create_policy(
            &self.pool,
            self.admin_id,
            &PolicyInput {
                record_class: RecordClass::DailyReport,
                expected_current_id: None,
                authority: "INVENTED-DAILY-SCHEDULE-2026".into(),
                retention_trigger: RetentionTrigger::FinalizedAt,
                retention_days: 30,
                action: RetentionAction::Destroy,
                reason: "Invented 30-day daily report schedule.".into(),
            },
        )
        .await
        .expect("call")
        .expect("policy");
        let _summary_policy_id = retention::create_policy(
            &self.pool,
            self.admin_id,
            &PolicyInput {
                record_class: RecordClass::WeeklySummary,
                expected_current_id: None,
                authority: "INVENTED-SUMMARY-SCHEDULE-2026".into(),
                retention_trigger: RetentionTrigger::FinalizedAt,
                retention_days: 30,
                action: RetentionAction::Destroy,
                reason: "Invented 30-day summary schedule.".into(),
            },
        )
        .await
        .expect("call")
        .expect("summary policy");
        let meta_policy_id = retention::create_policy(
            &self.pool,
            self.admin_id,
            &PolicyInput {
                record_class: RecordClass::DispositionEvent,
                expected_current_id: None,
                authority: "INVENTED-META-SCHEDULE-2026".into(),
                retention_trigger: RetentionTrigger::DisposedAt,
                retention_days: 365,
                action: RetentionAction::Destroy,
                reason: "Invented metadata retention schedule.".into(),
            },
        )
        .await
        .expect("call")
        .expect("meta policy");
        (daily_policy_id, meta_policy_id)
    }

    /// Creates a finalized daily report, optionally acknowledged by the
    /// trainee and optionally amended + re-finalized. Returns
    /// `(record_id, latest_version_id, latest_finalized_at)`.
    #[allow(clippy::too_many_lines)]
    pub async fn create_finalized_daily(
        &self,
        enrollment_id: i64,
        business_date: &str,
        narrative: &str,
        ack_response: Option<&str>,
        amend_reason: Option<&str>,
    ) -> (i64, i64, i64) {
        let session_id = training_sessions::create(
            &self.pool,
            self.executor_id,
            enrollment_id,
            &SessionInput {
                business_date: business_date.into(),
                timezone: "America/Los_Angeles".into(),
                local_start: format!("{business_date}T07:00"),
                local_end: Some(format!("{business_date}T17:00")),
                disposition: Some(Disposition::Completed),
                phase_id: Some(self.phase_id),
                trainer_user_ids: vec![self.trainer_id],
            },
        )
        .await
        .expect("session")
        .expect("ok");
        let record_id = evaluation_drafts::create(
            &self.pool,
            self.trainer_id,
            session_id,
            Some(self.daily_form_id),
        )
        .await
        .expect("draft")
        .expect("ok");
        let rev = draft_content::save(
            &self.pool,
            self.trainer_id,
            record_id,
            0,
            &DraftContent {
                ratings: vec![RatingEntry {
                    form_competency_id: self.form_comp_id,
                    value: Some(4),
                    not_observed: false,
                    modifier_ids: vec![],
                }],
                narratives: vec![NarrativeEntry {
                    form_narrative_id: self.form_narr_id,
                    text: narrative.into(),
                }],
            },
        )
        .await
        .expect("save")
        .expect("ok");
        let mut finalized = finalization::finalize(&self.pool, self.executor_id, record_id, rev)
            .await
            .expect("finalize")
            .expect("ok");

        if let Some(resp) = ack_response {
            let kind = if resp.is_empty() {
                TraineeAckKind::Acknowledged
            } else {
                TraineeAckKind::AcknowledgedWithResponse
            };
            acknowledgments::acknowledge(&self.pool, self.trainee_id, record_id, kind, resp)
                .await
                .expect("ack")
                .expect("ok");
        }

        if let Some(reason) = amend_reason {
            amendments::open(&self.pool, self.executor_id, record_id, reason)
                .await
                .expect("amend")
                .expect("ok");
            let rev2 = draft_content::save(
                &self.pool,
                self.trainer_id,
                record_id,
                rev + 1,
                &DraftContent {
                    ratings: vec![RatingEntry {
                        form_competency_id: self.form_comp_id,
                        value: Some(5),
                        not_observed: false,
                        modifier_ids: vec![],
                    }],
                    narratives: vec![NarrativeEntry {
                        form_narrative_id: self.form_narr_id,
                        text: format!("{narrative} (amended)"),
                    }],
                },
            )
            .await
            .expect("save v2")
            .expect("ok");
            finalized = finalization::finalize(&self.pool, self.executor_id, record_id, rev2)
                .await
                .expect("finalize v2")
                .expect("ok");
        }

        let version_id: i64 = sqlx::query_scalar(
            "SELECT id FROM evaluation_version WHERE evaluation_record_id = ?1 AND version_number = ?2",
        )
        .bind(record_id)
        .bind(finalized.version_number)
        .fetch_one(&self.pool)
        .await
        .expect("version id");
        (record_id, version_id, finalized.finalized_at)
    }

    /// Creates and finalizes a weekly summary linked to the given daily
    /// version IDs. Returns `(summary_record_id, finalized_at)`.
    pub async fn create_finalized_weekly_summary(
        &self,
        enrollment_id: i64,
        daily_version_ids: &[i64],
        narrative: &str,
    ) -> (i64, i64) {
        let record_id = summaries::create(
            &self.pool,
            self.trainer_id,
            enrollment_id,
            Some(self.summary_form_id),
        )
        .await
        .expect("summary")
        .expect("ok");
        let mut rev = 0;
        for &daily_vid in daily_version_ids {
            rev = summaries::add_link(&self.pool, self.trainer_id, record_id, daily_vid, rev)
                .await
                .expect("link")
                .expect("ok");
        }
        rev = draft_content::save(
            &self.pool,
            self.trainer_id,
            record_id,
            rev,
            &DraftContent {
                ratings: vec![],
                narratives: vec![NarrativeEntry {
                    form_narrative_id: self.summary_narr_id,
                    text: narrative.into(),
                }],
            },
        )
        .await
        .expect("save summary")
        .expect("ok");
        let finalized = finalization::finalize(&self.pool, self.executor_id, record_id, rev)
            .await
            .expect("finalize summary")
            .expect("ok");
        (record_id, finalized.finalized_at)
    }

    pub async fn dispose_records(
        &self,
        record_ids: Vec<i64>,
        evaluated_at: i64,
        retain_version_hashes: bool,
    ) {
        let backups = self.backups();
        let preview = retention::preview_disposition_at(
            &self.pool,
            self.executor_id,
            &DispositionPreviewInput {
                record_ids: record_ids.clone(),
            },
            Some(&backups),
            evaluated_at,
        )
        .await
        .expect("preview call")
        .expect("preview ok");
        assert!(preview.eligible, "preview blocked: {preview:#?}");
        let result = retention::execute_disposition_at(
            &self.pool,
            self.executor_id,
            &DispositionExecutionInput {
                record_ids,
                confirmation_digest: preview.confirmation_digest,
                expires_at: preview.expires_at,
                authority_reference: "INVENTED-DISP-AUTH-2026".into(),
                reason_code: DispositionReasonCode::ScheduledRetentionElapsed,
                retain_version_hashes,
            },
            &backups,
            evaluated_at + 1,
        )
        .await
        .expect("execute call")
        .expect("execute ok");
        assert_eq!(result.state.as_str(), "completed");
    }

    pub async fn insert_boundary_checkpoint(&self, meta_policy_id: i64, through: i64) {
        let run_id = sqlx::query(
            "INSERT INTO disposition_run
             (actor_user_id, confirmation_digest, authority_reference, reason_code, method,
              state, started_at, completed_at)
             VALUES (?1, ?2, 'INVENTED-BOUNDARY-AUTH-2026', 'metadata_retention_elapsed',
                     'lawful_destruction', 'completed', ?3, ?3)",
        )
        .bind(self.executor_id)
        .bind("b".repeat(64))
        .bind(through + 10)
        .execute(&self.pool)
        .await
        .expect("insert boundary run")
        .last_insert_rowid();
        sqlx::query(
            "INSERT INTO disposition_boundary_checkpoint
             (disposition_run_id, metadata_policy_id, authority_reference, reason_code,
              expired_event_count, boundary_through_disposed_at, recorded_at, recorded_by)
             VALUES (?1, ?2, 'INVENTED-BOUNDARY-AUTH-2026', 'metadata_retention_elapsed', 3, ?3, ?4, ?5)",
        )
        .bind(run_id)
        .bind(meta_policy_id)
        .bind(through)
        .bind(through + 10)
        .bind(self.executor_id)
        .execute(&self.pool)
        .await
        .expect("insert boundary checkpoint");
    }

    pub fn app(&self) -> axum::Router {
        http::router(AppState::new(self.pool.clone()))
    }
}

pub(crate) fn entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).expect("entry");
            let mut buf = Vec::new();
            let name = file.name().expect("name").into_owned();
            file.read_to_end(&mut buf).expect("read");
            (name, buf)
        })
        .collect()
}

pub(crate) fn repack(items: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in items {
            writer.start_file(name, opts).expect("start");
            writer.write_all(data).expect("write");
        }
        writer.finish().expect("finish");
    }
    cursor.into_inner()
}

pub(crate) fn canonical_json<T: serde::Serialize>(value: &T) -> Vec<u8> {
    let val = serde_json::to_value(value).expect("to value");
    canonical::canonical_bytes(&val).expect("canonical")
}

pub(crate) fn edit_json(raw: &[u8], f: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut val: serde_json::Value = serde_json::from_slice(raw).expect("json");
    f(&mut val);
    canonical::canonical_bytes(&val).expect("canonical")
}

pub(crate) fn with_manifest(
    listed: &[(String, Vec<u8>)],
    f: impl FnOnce(&mut serde_json::Value),
) -> Vec<u8> {
    let mut edit = Some(f);
    let updated: Vec<(String, Vec<u8>)> = listed
        .iter()
        .map(|(name, data)| {
            if name == ARCHIVE_MANIFEST_PATH {
                (name.clone(), edit_json(data, edit.take().expect("once")))
            } else {
                (name.clone(), data.clone())
            }
        })
        .collect();
    repack(&updated)
}

async fn login_cookie(app: &axum::Router, username: &str) -> String {
    let req = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "username": username,
                "password": support::password(),
            })
            .to_string(),
        ))
        .expect("req");
    let res = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(res.status(), StatusCode::OK);
    let headers: &HeaderMap = res.headers();
    headers
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|s| {
            s.split(';')
                .next()
                .filter(|p| p.starts_with("consolebook_session="))
        })
        .expect("session cookie")
        .to_owned()
}

#[tokio::test]
async fn packet_v2_without_disposition_has_null_evidence() {
    let fx = PacketDispFixture::new().await;
    let (_, daily_vid, _) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-01",
            "Invented clean daily report.",
            Some(""),
            None,
        )
        .await;
    fx.create_finalized_weekly_summary(
        fx.enrollment_id,
        &[daily_vid],
        "Invented clean weekly summary.",
    )
    .await;

    let packet = trainee_packet::export_at(&fx.pool, fx.trainee_id, fx.enrollment_id, EXPORTED_AT)
        .await
        .expect("call")
        .expect("packed");
    assert_eq!(packet.unit_count, 2);
    assert_eq!(packet.disposed_record_count, 0);
    assert_eq!(packet.boundary_checkpoint_count, 0);

    let listed = entries(&packet.bytes);
    assert!(
        !listed
            .iter()
            .any(|(name, _)| name == DISPOSITION_EVIDENCE_PATH),
        "no disposition/evidence.json when nothing disposed"
    );
    let manifest: PacketManifest = serde_json::from_slice(&listed[0].1).expect("manifest");
    assert_eq!(manifest.format_version, PACKET_FORMAT_VERSION);
    assert!(manifest.disposition_evidence.is_none());

    let report = export_verify::verify_archive(&packet.bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(report.kind, Some(ArchiveKind::TraineePacket));
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::RetainedContentOnly
    );
    assert!(report.disposition.is_none());
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mixed_packet_carries_retained_summary_signoffs_and_disposed_evidence_without_leaks() {
    let fx = PacketDispFixture::new().await;
    let (_, meta_policy_id) = fx.set_destroy_policies().await;

    let (retained_daily_id, retained_daily_version_id, _) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-01",
            "Invented retained daily narrative.",
            Some("Invented retained trainee response."),
            Some("Invented retained amendment reason."),
        )
        .await;
    let (summary_id, _) = fx
        .create_finalized_weekly_summary(
            fx.enrollment_id,
            &[retained_daily_version_id],
            "Invented retained weekly summary narrative.",
        )
        .await;

    let sentinel_narr = "SENTINEL_DISPOSED_NARRATIVE_ALPHA_991";
    let sentinel_ack = "SENTINEL_DISPOSED_ACK_RESPONSE_BETA_992";
    let sentinel_amend = "SENTINEL_DISPOSED_AMEND_REASON_GAMMA_993";
    let (disposed_hashed_id, _, fin_hashed) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-02",
            sentinel_narr,
            Some(sentinel_ack),
            Some(sentinel_amend),
        )
        .await;
    let sentinel_unhashed = "SENTINEL_DISPOSED_UNHASHED_DELTA_994";
    let (disposed_unhashed_id, _, fin_unhashed) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-03",
            sentinel_unhashed,
            None,
            None,
        )
        .await;

    let evaluated_at = fin_hashed.max(fin_unhashed) + 31 * SECONDS_PER_DAY;
    fx.dispose_records(vec![disposed_hashed_id], evaluated_at, true)
        .await;
    fx.dispose_records(vec![disposed_unhashed_id], evaluated_at + 10, false)
        .await;
    fx.insert_boundary_checkpoint(meta_policy_id, evaluated_at + 20)
        .await;
    let exported_at = evaluated_at + 100;

    let packet = trainee_packet::export_at(&fx.pool, fx.trainee_id, fx.enrollment_id, exported_at)
        .await
        .expect("call")
        .expect("packed");
    // 2 versions of retained daily + 1 version of retained summary = 3 retained units.
    assert_eq!(packet.unit_count, 3);
    assert_eq!(packet.disposed_record_count, 2);
    assert_eq!(packet.boundary_checkpoint_count, 1);

    // Raw ZIP bytes must contain zero destroyed narrative, response, or amendment text.
    let raw_text = String::from_utf8_lossy(&packet.bytes);
    for sentinel in [
        sentinel_narr,
        sentinel_ack,
        sentinel_amend,
        sentinel_unhashed,
    ] {
        assert!(
            !raw_text.contains(sentinel),
            "destroyed sentinel leaked into packet bytes: {sentinel}"
        );
    }

    let listed = entries(&packet.bytes);
    assert_eq!(
        listed.last().map(|(n, _)| n.as_str()),
        Some(DISPOSITION_EVIDENCE_PATH),
        "disposition/evidence.json is the final entry after packet documents"
    );

    // Retained acknowledgments and amendments belong solely to retained records;
    // signoffs remain intact.
    let acks: Vec<AcknowledgmentDoc> = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == "packet/acknowledgments.json")
            .expect("acks")
            .1,
    )
    .expect("parse acks");
    assert!(acks.iter().all(|a| a.record_id == retained_daily_id));
    let amends: Vec<AmendmentDoc> = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == "packet/amendments.json")
            .expect("amends")
            .1,
    )
    .expect("parse amends");
    assert!(amends.iter().all(|a| a.record_id == retained_daily_id));
    let signoffs: Vec<SignoffDoc> = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == "packet/signoffs.json")
            .expect("signoffs")
            .1,
    )
    .expect("parse signoffs");
    assert_eq!(signoffs.len(), 1);
    assert_eq!(signoffs[0].task_id, fx.task_id);

    let report = export_verify::verify_archive(&packet.bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(report.kind, Some(ArchiveKind::TraineePacket));
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::MixedRetainedAndDisposed
    );
    assert_eq!(report.units.len(), 3);
    assert!(report.units.iter().any(|u| u.record_id == summary_id));
    assert_eq!(report.documents.len(), 4);
    let disp = report.disposition.as_ref().expect("disposition report");
    assert_eq!(disp.dispositions.len(), 2);
    assert_eq!(disp.boundary_checkpoints.len(), 1);
}

#[tokio::test]
async fn fully_disposed_packet_keeps_enrollment_and_signoffs_with_zero_units() {
    let fx = PacketDispFixture::new().await;
    fx.set_destroy_policies().await;

    let sentinel_daily = "SENTINEL_FULL_DISP_DAILY_777";
    let sentinel_summary = "SENTINEL_FULL_DISP_SUMMARY_888";
    let (daily_id, daily_version_id, fin_daily) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-05",
            sentinel_daily,
            Some("SENTINEL_FULL_DISP_ACK_778"),
            None,
        )
        .await;
    let (summary_id, fin_summary) = fx
        .create_finalized_weekly_summary(fx.enrollment_id, &[daily_version_id], sentinel_summary)
        .await;

    // Dispose daily + dependent weekly summary together in one explicit batch.
    let evaluated_at = fin_daily.max(fin_summary) + 31 * SECONDS_PER_DAY;
    fx.dispose_records(vec![daily_id, summary_id], evaluated_at, true)
        .await;

    let packet = trainee_packet::export_at(
        &fx.pool,
        fx.trainee_id,
        fx.enrollment_id,
        evaluated_at + 100,
    )
    .await
    .expect("call")
    .expect("packed");
    assert_eq!(packet.unit_count, 0);
    assert_eq!(packet.disposed_record_count, 2);

    let raw = String::from_utf8_lossy(&packet.bytes);
    for sentinel in [
        sentinel_daily,
        sentinel_summary,
        "SENTINEL_FULL_DISP_ACK_778",
    ] {
        assert!(!raw.contains(sentinel), "leaked {sentinel}");
    }

    let report = export_verify::verify_archive(&packet.bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(report.content_status(), ArchiveContentStatus::FullyDisposed);
    assert_eq!(report.units.len(), 0);
    assert_eq!(report.documents.len(), 4);
    assert_eq!(
        report
            .disposition
            .as_ref()
            .expect("disp")
            .dispositions
            .len(),
        2
    );
}

#[tokio::test]
async fn boundary_only_packet_reports_policy_boundary_honestly() {
    let fx = PacketDispFixture::new().await;
    let (_, meta_policy_id) = fx.set_destroy_policies().await;
    fx.insert_boundary_checkpoint(meta_policy_id, EXPORTED_AT - 100)
        .await;

    let packet =
        trainee_packet::export_at(&fx.pool, fx.admin_id, fx.other_enrollment_id, EXPORTED_AT)
            .await
            .expect("call")
            .expect("packed");
    assert_eq!(packet.unit_count, 0);
    assert_eq!(packet.disposed_record_count, 0);
    assert_eq!(packet.boundary_checkpoint_count, 1);

    let report = export_verify::verify_archive(&packet.bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::PolicyBoundaryOnly
    );
    assert_eq!(report.documents.len(), 4);
}

#[tokio::test]
async fn concurrent_disposition_always_yields_coherent_verifying_packets() {
    let fx = PacketDispFixture::new().await;
    fx.set_destroy_policies().await;

    let (r1, _, f1) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-01",
            "Invented concurrent retained record.",
            Some(""),
            None,
        )
        .await;
    let (r2, _, f2) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-02",
            "SENTINEL_CONCURRENT_VICTIM_555",
            Some("SENTINEL_CONCURRENT_ACK_556"),
            None,
        )
        .await;
    let backups = fx.backups();
    let evaluated_at = f1.max(f2) + 31 * SECONDS_PER_DAY;
    let preview = retention::preview_disposition_at(
        &fx.pool,
        fx.executor_id,
        &DispositionPreviewInput {
            record_ids: vec![r2],
        },
        Some(&backups),
        evaluated_at,
    )
    .await
    .expect("preview")
    .expect("ok");

    let pool_a = fx.pool.clone();
    let pool_b = fx.pool.clone();
    let enrollment_id = fx.enrollment_id;
    let trainee_id = fx.trainee_id;
    let executor_id = fx.executor_id;

    let packer = tokio::spawn(async move {
        let mut packets = Vec::new();
        for i in 0..8 {
            let p = trainee_packet::export_at(
                &pool_a,
                trainee_id,
                enrollment_id,
                evaluated_at + 100 + i,
            )
            .await
            .expect("call")
            .expect("packed");
            packets.push(p);
        }
        packets
    });
    let disposer = tokio::spawn(async move {
        retention::execute_disposition_at(
            &pool_b,
            executor_id,
            &DispositionExecutionInput {
                record_ids: vec![r2],
                confirmation_digest: preview.confirmation_digest,
                expires_at: preview.expires_at,
                authority_reference: "INVENTED-DISP-AUTH-2026".into(),
                reason_code: DispositionReasonCode::ScheduledRetentionElapsed,
                retain_version_hashes: true,
            },
            &backups,
            evaluated_at + 1,
        )
        .await
        .expect("exec")
        .expect("ok");
    });

    let (packets, ()) = tokio::try_join!(packer, disposer).expect("join");
    for packet in packets {
        let report = export_verify::verify_archive(&packet.bytes);
        assert!(
            report.verified(),
            "incoherent concurrent packet: {report:#?}"
        );
        assert!(report.units.iter().any(|u| u.record_id == r1));
        let has_victim_unit = report.units.iter().any(|u| u.record_id == r2);
        let has_victim_tombstone = report
            .disposition
            .as_ref()
            .is_some_and(|d| d.dispositions.iter().any(|e| e.evaluation_record_id == r2));
        assert_ne!(
            has_victim_unit, has_victim_tombstone,
            "victim record {r2} must appear in exactly one of retained units or disposed tombstones"
        );
        if has_victim_tombstone {
            let raw = String::from_utf8_lossy(&packet.bytes);
            assert!(!raw.contains("SENTINEL_CONCURRENT_VICTIM_555"));
            assert!(!raw.contains("SENTINEL_CONCURRENT_ACK_556"));
        }
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn superseded_summary_version_pin_still_blocks_daily_disposition_alone() {
    let fx = PacketDispFixture::new().await;
    fx.set_destroy_policies().await;

    let (daily_a_id, first_daily_version_id, fin_a) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-01",
            "Invented daily A linked only in summary v1.",
            Some(""),
            None,
        )
        .await;
    let (_, second_daily_version_id, fin_b) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-02",
            "Invented daily B kept in summary v2.",
            Some(""),
            None,
        )
        .await;
    let (summary_id, _) = fx
        .create_finalized_weekly_summary(
            fx.enrollment_id,
            &[first_daily_version_id, second_daily_version_id],
            "Invented weekly summary v1 covering A and B.",
        )
        .await;

    // Amend summary to unlink daily A and reseal as v2: summary_daily_link no
    // longer mentions daily A, but immutable summary v1 still pins daily A.
    amendments::open(
        &fx.pool,
        fx.executor_id,
        summary_id,
        "Invented summary amendment unlinking daily A.",
    )
    .await
    .expect("call")
    .expect("amend");
    let cur_rev: i64 = sqlx::query_scalar("SELECT revision FROM evaluation_record WHERE id = ?1")
        .bind(summary_id)
        .fetch_one(&fx.pool)
        .await
        .expect("rev");
    let rev_after_unlink = summaries::remove_link(
        &fx.pool,
        fx.trainer_id,
        summary_id,
        first_daily_version_id,
        cur_rev,
    )
    .await
    .expect("call")
    .expect("unlinked");
    let fin_v2 = finalization::finalize(&fx.pool, fx.executor_id, summary_id, rev_after_unlink)
        .await
        .expect("call")
        .expect("finalized v2");

    let evaluated_at = fin_a.max(fin_b).max(fin_v2.finalized_at) + 31 * SECONDS_PER_DAY;
    let backups = fx.backups();

    // Disposing daily A alone MUST be blocked because retained summary v1 still pins it.
    let blocked = retention::preview_disposition_at(
        &fx.pool,
        fx.executor_id,
        &DispositionPreviewInput {
            record_ids: vec![daily_a_id],
        },
        Some(&backups),
        evaluated_at,
    )
    .await
    .expect("preview")
    .expect("ok");
    assert!(
        !blocked.eligible,
        "daily pinned by historical summary v1 must be blocked: {blocked:#?}"
    );
    assert!(
        blocked
            .targets
            .iter()
            .flat_map(|item| item.blockers.iter())
            .any(|b| matches!(
                b,
                retention::DispositionBlocker::DependentSummaryRetained { summary_record_ids }
                if summary_record_ids.contains(&summary_id)
            )),
        "expected DependentSummaryRetained naming summary {summary_id}: {blocked:#?}"
    );

    // Jointly disposing [daily A, summary] succeeds, and the resulting packet verifies!
    fx.dispose_records(vec![daily_a_id, summary_id], evaluated_at, true)
        .await;
    let packet = trainee_packet::export_at(
        &fx.pool,
        fx.trainee_id,
        fx.enrollment_id,
        evaluated_at + 100,
    )
    .await
    .expect("call")
    .expect("packed");
    let report = export_verify::verify_archive(&packet.bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::MixedRetainedAndDisposed
    );
    assert_eq!(report.units.len(), 1);
    assert_eq!(
        report
            .disposition
            .as_ref()
            .expect("disp")
            .dispositions
            .len(),
        2
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn http_packet_delivery_and_file_only_cli_verification() {
    let fx = PacketDispFixture::new().await;
    let (_, meta_policy_id) = fx.set_destroy_policies().await;
    fx.create_finalized_daily(
        fx.enrollment_id,
        "2026-06-01",
        "Invented retained HTTP packet narrative.",
        Some(""),
        None,
    )
    .await;
    let (victim, _, fin) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-02",
            "SENTINEL_HTTP_DISPOSED_321",
            Some("SENTINEL_HTTP_ACK_322"),
            None,
        )
        .await;
    let evaluated_at = fin + 31 * SECONDS_PER_DAY;
    fx.dispose_records(vec![victim], evaluated_at, true).await;
    fx.insert_boundary_checkpoint(meta_policy_id, evaluated_at + 10)
        .await;

    let app = fx.app();
    let trainee_cookie = login_cookie(&app, "taylor.trainee").await;
    let outsider_cookie = login_cookie(&app, "robin.outsider").await;

    // Outsider trainer is refused with 403.
    let forbidden = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/enrollments/{}/packet", fx.enrollment_id))
                .header(COOKIE, &outsider_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // Trainee downloads their own post-disposition packet cleanly.
    let ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/enrollments/{}/packet", fx.enrollment_id))
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(
        ok.headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("consolebook-packet-enrollment-"))
    );
    let body = ok.into_body().collect().await.expect("body").to_bytes();
    let raw = String::from_utf8_lossy(&body);
    assert!(!raw.contains("SENTINEL_HTTP_DISPOSED_321"));
    assert!(!raw.contains("SENTINEL_HTTP_ACK_322"));

    // Verify with the compiled binary in a completely empty working dir with
    // CONSOLEBOOK_DATA_DIR unset (true file-only verification).
    let bin = env!("CARGO_BIN_EXE_consolebook-server");
    let cli_dir = tempfile::tempdir().expect("cli tmp");
    let mixed_path = cli_dir.path().join("mixed-packet.zip");
    let full_path = cli_dir.path().join("fully-disposed-packet.zip");
    let boundary_path = cli_dir.path().join("boundary-packet.zip");
    std::fs::write(&mixed_path, &body).expect("write mixed");
    std::fs::write(
        &full_path,
        include_bytes!("../fixtures/trainee-packet-v2-fully-disposed.zip"),
    )
    .expect("write full");
    std::fs::write(
        &boundary_path,
        include_bytes!("../fixtures/trainee-packet-v2-boundary-only.zip"),
    )
    .expect("write boundary");

    for (path, expected_fragments) in [
        (
            &mixed_path,
            vec![
                "kind          trainee packet",
                "1 of 1 retained units and 4 of 4 documents",
                "1 lawfully disposed record(s)",
                "self-consistency only",
            ],
        ),
        (
            &full_path,
            vec![
                "kind          trainee packet",
                "consistent (fully disposed scope): 0 retained units and 4 of 4 documents",
                "lawfully disposed record(s)",
                "self-consistency only",
            ],
        ),
        (
            &boundary_path,
            vec![
                "kind          trainee packet",
                "consistent (policy boundary only): 0 retained units and 4 of 4 documents",
                "intentional policy boundary checkpoint(s)",
                "self-consistency only",
            ],
        ),
    ] {
        let out = Command::new(bin)
            .args(["export", "verify"])
            .arg(path)
            .current_dir(cli_dir.path())
            .env_remove("CONSOLEBOOK_DATA_DIR")
            .output()
            .expect("run cli");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "CLI failed: {stdout}\n{stderr}");
        for fragment in expected_fragments {
            assert!(
                stdout.contains(fragment),
                "CLI output missing {fragment:?}:\n{stdout}"
            );
        }
    }
    // No data directory or sidecar was created in the empty directory.
    let mut names: Vec<String> = std::fs::read_dir(cli_dir.path())
        .expect("read dir")
        .map(|e| e.expect("e").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "boundary-packet.zip",
            "fully-disposed-packet.zip",
            "mixed-packet.zip",
        ]
    );
}
