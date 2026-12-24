//! Deterministic Typst PDF rendering for finalized evaluation records (#288).
//! Every fixture is invented.

use std::fs;
use std::process::Command;

use axum::body::Body;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE};
use axum::http::{Request, StatusCode};
use consolebook_server::capabilities::RoleBundle;
use consolebook_server::draft_content::{self, DraftContent, NarrativeEntry, RatingEntry};
use consolebook_server::programs::{
    self, AnchorDef, CompetencyDef, FormCompetencyDef, FormDef, ModifierDef, NarrativeDef,
    PolicyDef, RecordType, ScaleDef, ScaleKind, TaskDef, VersionContent,
};
use consolebook_server::record_export::{self, Scope};
use consolebook_server::record_pdf::{self, PdfRefusal};
use consolebook_server::training_sessions::{self, Disposition, SessionInput};
use consolebook_server::{
    amendments, assignments, data_dir::DataDir, enrollments, evaluation_drafts, finalization,
    setup, storage, summaries,
};
use http_body_util::BodyExt;
use tower::ServiceExt;

mod support;

const OPEN_POLICY: PolicyDef = PolicyDef {
    review_approved: false,
    required_narratives: false,
    ratings_complete: false,
};

struct Fixture {
    _tmp: tempfile::TempDir,
    pool: sqlx::SqlitePool,
    coordinator_id: i64,
    cto_id: i64,
    learner_id: i64,
    outsider_id: i64,
    enrollment_id: i64,
    weekly_form_id: i64,
    modifier_id: i64,
}

impl Fixture {
    #[allow(clippy::too_many_lines)]
    async fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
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
            "Example County Communications",
            "avery.admin",
            "Avery Admin",
            support::password(),
        )
        .await
        .expect("init")
        .expect("ok");

        let coordinator_id = support::user_with_role(
            &pool,
            admin_id,
            "casey.coordinator",
            "Casey Coordinator",
            "CRD-050",
            "Training Coordinator",
            RoleBundle::Coordinator,
        )
        .await;
        let cto_id = support::user_with_role(
            &pool,
            admin_id,
            "jordan.trainer",
            "Jordan Trainer",
            "TRN-101",
            "Communications Training Officer",
            RoleBundle::Trainer,
        )
        .await;
        let learner_id = support::user_with_role(
            &pool,
            admin_id,
            "riley.trainee",
            "Riley Trainee",
            "EMP-204",
            "Telecommunicator Trainee",
            RoleBundle::Trainee,
        )
        .await;
        let outsider_id = support::user_with_role(
            &pool,
            admin_id,
            "sam.outsider",
            "Sam Outsider",
            "EMP-999",
            "Telecommunicator Trainee",
            RoleBundle::Trainee,
        )
        .await;

        let content = VersionContent {
            name: "Invented Dispatch Academy".into(),
            label: "2026.1".into(),
            description: "Invented program for PDF rendering tests.".into(),
            phases: Vec::new(),
            phase_transitions: Vec::new(),
            competencies: vec![CompetencyDef {
                category: "Call Handling".into(),
                name: "Emergency Call Interrogation".into(),
                description: "Obtains location, callback, and life-safety facts.".into(),
                tasks: vec![
                    TaskDef {
                        prompt: "Verify ALI/ANI".into(),
                        citations: Vec::new(),
                    },
                    TaskDef {
                        prompt: "Confirm cross streets".into(),
                        citations: Vec::new(),
                    },
                ],
                citations: Vec::new(),
            }],
            rating_scales: vec![ScaleDef {
                name: "Standard 1-7".into(),
                kind: ScaleKind::AnchoredNumeric,
                min_value: Some(1),
                max_value: Some(7),
                anchors: vec![
                    AnchorDef {
                        value: 1,
                        label: "Not Acceptable".into(),
                        definition: "Requires immediate intervention.".into(),
                    },
                    AnchorDef {
                        value: 4,
                        label: "Acceptable".into(),
                        definition: "Meets solo-operator standard.".into(),
                    },
                    AnchorDef {
                        value: 7,
                        label: "Superior".into(),
                        definition: "Consistently exceeds standard.".into(),
                    },
                ],
            }],
            rating_modifiers: vec![ModifierDef {
                code: "NRT".into(),
                label: "Not Responding to Training".into(),
                description: "Repeated coaching without improvement.".into(),
            }],
            evaluation_forms: vec![
                FormDef {
                    record_type: RecordType::DailyReport,
                    name: "Daily Observation Report".into(),
                    instructions: "Evaluate observed shift performance.".into(),
                    competencies: vec![FormCompetencyDef {
                        competency: "Emergency Call Interrogation".into(),
                        rating_scale: "Standard 1-7".into(),
                    }],
                    narratives: vec![NarrativeDef {
                        prompt: "Shift narrative".into(),
                        required: false,
                    }],
                },
                FormDef {
                    record_type: RecordType::WeeklySummary,
                    name: "Weekly Summary".into(),
                    instructions: "Summarize weekly training trajectory.".into(),
                    competencies: Vec::new(),
                    narratives: vec![NarrativeDef {
                        prompt: "Weekly overview".into(),
                        required: false,
                    }],
                },
            ],
            citations: Vec::new(),
            finalization_policy: OPEN_POLICY,
        };

        let program_id = programs::create_program(&pool, admin_id, &content.name)
            .await
            .expect("call")
            .expect("program");
        let version_id = programs::create_version(&pool, admin_id, program_id, &content)
            .await
            .expect("call")
            .expect("version");
        programs::publish_version(&pool, admin_id, version_id)
            .await
            .expect("call")
            .expect("publish");

        let enrollment_id = enrollments::enroll(&pool, admin_id, version_id, learner_id)
            .await
            .expect("call")
            .expect("enrollment");
        assignments::create(&pool, admin_id, enrollment_id, cto_id)
            .await
            .expect("call")
            .expect("assign");

        let weekly_form_id: i64 = sqlx::query_scalar(
            "SELECT id FROM evaluation_form WHERE program_version_id = ?1 AND record_type = 'weekly_summary'",
        )
        .bind(version_id)
        .fetch_one(&pool)
        .await
        .expect("weekly form");
        let modifier_id: i64 = sqlx::query_scalar(
            "SELECT id FROM rating_modifier WHERE program_version_id = ?1 LIMIT 1",
        )
        .bind(version_id)
        .fetch_one(&pool)
        .await
        .expect("modifier");

        Self {
            _tmp: tmp,
            pool,
            coordinator_id,
            cto_id,
            learner_id,
            outsider_id,
            enrollment_id,
            weekly_form_id,
            modifier_id,
        }
    }

    fn app(&self) -> axum::Router {
        consolebook_server::http::router(consolebook_server::http::AppState::new(self.pool.clone()))
    }

    async fn cookie_header(&self, username: &str) -> String {
        let token = support::login(self.app(), username, support::password()).await;
        format!("{}={token}", consolebook_server::http::SESSION_COOKIE)
    }

    async fn create_finalized_daily(&self, date: &str, narrative: &str) -> (i64, i64) {
        let session_id = training_sessions::create(
            &self.pool,
            self.cto_id,
            self.enrollment_id,
            &SessionInput {
                business_date: date.to_owned(),
                timezone: "America/Chicago".to_owned(),
                local_start: format!("{date}T08:00"),
                local_end: Some(format!("{date}T16:00")),
                disposition: Some(Disposition::Completed),
                phase_id: None,
                trainer_user_ids: vec![self.cto_id],
            },
        )
        .await
        .expect("call")
        .expect("session");
        let draft_id = evaluation_drafts::create(&self.pool, self.cto_id, session_id, None)
            .await
            .expect("call")
            .expect("draft");
        let workspace = evaluation_drafts::workspace(&self.pool, self.cto_id, draft_id)
            .await
            .expect("call")
            .expect("workspace");
        let rev = draft_content::save(
            &self.pool,
            self.cto_id,
            draft_id,
            workspace.detail.revision,
            &DraftContent {
                ratings: vec![RatingEntry {
                    form_competency_id: workspace.form.competencies[0].form_competency_id,
                    value: Some(4),
                    not_observed: false,
                    modifier_ids: vec![self.modifier_id],
                }],
                narratives: vec![NarrativeEntry {
                    form_narrative_id: workspace.form.narratives[0].form_narrative_id,
                    text: narrative.to_owned(),
                }],
            },
        )
        .await
        .expect("call")
        .expect("save");
        finalization::finalize(&self.pool, self.coordinator_id, draft_id, rev)
            .await
            .expect("call")
            .expect("finalize");
        let version_id: i64 = sqlx::query_scalar(
            "SELECT id FROM evaluation_version
             WHERE evaluation_record_id = ?1 AND version_number = 1",
        )
        .bind(draft_id)
        .fetch_one(&self.pool)
        .await
        .expect("version id");
        (draft_id, version_id)
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn renders_deterministic_immutable_pdfs_for_daily_amended_weekly_and_unicode() {
    let fx = Fixture::new().await;

    // Include Unicode, Typst markup metacharacters, and a long multi-page narrative.
    let tricky_paragraph = "Invented shift notes with Typst chars: #heading $math$ @ref *bold* _italic_ `code` \\ <tag> /* comment */ — naïve café 日本語 911.";
    let long_narrative = (1..=35)
        .map(|i| format!("Paragraph {i}: {tricky_paragraph}"))
        .collect::<Vec<_>>()
        .join("\n\n");

    let (daily_id, daily_v1_id) = fx
        .create_finalized_daily("2026-06-01", &long_narrative)
        .await;

    // Repeated renders are byte-for-byte identical.
    let first = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("rendered");
    let second = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("rendered");
    assert!(first.bytes.starts_with(b"%PDF-"));
    assert_eq!(
        first.file_name,
        format!("consolebook-record-{daily_id}-v1.pdf")
    );
    assert_eq!(
        first.bytes, second.bytes,
        "repeated renders of the same finalized version must be byte-for-byte identical"
    );

    // Mutating the trainee's display_name in the live DB must NOT change the historical PDF.
    sqlx::query("UPDATE user SET display_name = 'Riley Renamed' WHERE id = ?1")
        .bind(fx.learner_id)
        .execute(&fx.pool)
        .await
        .expect("rename");
    let after_rename = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("rendered");
    assert_eq!(
        first.bytes, after_rename.bytes,
        "historical PDF must render solely from stored envelope, unaffected by live user renames"
    );

    // Amend to v2 and confirm v1 and v2 both render and differ.
    amendments::open(
        &fx.pool,
        fx.coordinator_id,
        daily_id,
        "Invented clarification.",
    )
    .await
    .expect("call")
    .expect("amend");
    let workspace = evaluation_drafts::workspace(&fx.pool, fx.cto_id, daily_id)
        .await
        .expect("call")
        .expect("workspace");
    let rev2 = draft_content::save(
        &fx.pool,
        fx.cto_id,
        daily_id,
        workspace.detail.revision,
        &DraftContent {
            ratings: vec![RatingEntry {
                form_competency_id: workspace.form.competencies[0].form_competency_id,
                value: Some(7),
                not_observed: false,
                modifier_ids: Vec::new(),
            }],
            narratives: vec![NarrativeEntry {
                form_narrative_id: workspace.form.narratives[0].form_narrative_id,
                text: "Invented amended narrative v2.".into(),
            }],
        },
    )
    .await
    .expect("call")
    .expect("save v2");
    finalization::finalize(&fx.pool, fx.coordinator_id, daily_id, rev2)
        .await
        .expect("call")
        .expect("finalize v2");

    let v1_after = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("v1");
    let v2 = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 2)
        .await
        .expect("call")
        .expect("v2");
    assert_eq!(v1_after.bytes, first.bytes);
    assert!(v2.bytes.starts_with(b"%PDF-"));
    assert_ne!(v1_after.bytes, v2.bytes);

    // Schema-2 Weekly Summary referencing daily v1 also renders cleanly.
    let summary_id = summaries::create(
        &fx.pool,
        fx.cto_id,
        fx.enrollment_id,
        Some(fx.weekly_form_id),
    )
    .await
    .expect("call")
    .expect("summary");
    let summary_ws = evaluation_drafts::workspace(&fx.pool, fx.cto_id, summary_id)
        .await
        .expect("call")
        .expect("summary ws");
    let rev = summaries::add_link(
        &fx.pool,
        fx.cto_id,
        summary_id,
        daily_v1_id,
        summary_ws.detail.revision,
    )
    .await
    .expect("call")
    .expect("link");
    finalization::finalize(&fx.pool, fx.coordinator_id, summary_id, rev)
        .await
        .expect("call")
        .expect("finalize summary");
    let summary_pdf = record_pdf::render_version(&fx.pool, fx.learner_id, summary_id, 1)
        .await
        .expect("call")
        .expect("summary pdf");
    assert!(summary_pdf.bytes.starts_with(b"%PDF-"));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn pdf_http_authorization_and_offline_cli_match_byte_for_byte() {
    let fx = Fixture::new().await;
    let (daily_id, _) = fx
        .create_finalized_daily("2026-06-02", "Invented shift narrative for HTTP and CLI.")
        .await;

    // Outsider is refused (403).
    let outsider_cookie = fx.cookie_header("sam.outsider").await;
    let res = fx
        .app()
        .oneshot(
            Request::get(format!("/api/drafts/{daily_id}/versions/1/pdf"))
                .header(COOKIE, &outsider_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        record_pdf::render_version(&fx.pool, fx.outsider_id, daily_id, 1)
            .await
            .expect("call"),
        Err(PdfRefusal::CapabilityRequired)
    );

    // Missing version / missing record return 404.
    let trainee_cookie = fx.cookie_header("riley.trainee").await;
    let missing_ver = fx
        .app()
        .oneshot(
            Request::get(format!("/api/drafts/{daily_id}/versions/9/pdf"))
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(missing_ver.status(), StatusCode::NOT_FOUND);

    let missing_rec = fx
        .app()
        .oneshot(
            Request::get("/api/drafts/99999/versions/1/pdf")
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(missing_rec.status(), StatusCode::NOT_FOUND);

    // Trainee downloads their own finalized record PDF.
    let ok = fx
        .app()
        .oneshot(
            Request::get(format!("/api/drafts/{daily_id}/versions/1/pdf"))
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(
        ok.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/pdf")
    );
    assert_eq!(
        ok.headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok()),
        Some(format!("attachment; filename=\"consolebook-record-{daily_id}-v1.pdf\"").as_str())
    );
    let http_bytes = ok
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    assert!(http_bytes.starts_with(b"%PDF-"));

    // Export an archive and render offline via `consolebook-server export pdf` (no DB!).
    let archive = record_export::export_at(
        &fx.pool,
        fx.cto_id,
        Scope::Record {
            record_id: daily_id,
        },
        1_788_289_200,
    )
    .await
    .expect("call")
    .expect("export");
    let cli_dir = tempfile::tempdir().expect("cli tmp");
    let zip_path = cli_dir.path().join("record.zip");
    let out_dir = cli_dir.path().join("pdfs");
    fs::write(&zip_path, &archive.bytes).expect("write zip");

    let output = Command::new(env!("CARGO_BIN_EXE_consolebook-server"))
        .args(["export", "pdf"])
        .arg(&zip_path)
        .arg("--output")
        .arg(&out_dir)
        .output()
        .expect("run cli");
    assert!(
        output.status.success(),
        "cli failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cli_pdf = fs::read(out_dir.join(format!("consolebook-record-{daily_id}-v1.pdf")))
        .expect("read cli pdf");
    assert_eq!(
        cli_pdf, http_bytes,
        "offline CLI export pdf must match HTTP PDF byte-for-byte"
    );

    // Tampered archive is refused before rendering.
    let bad_zip = cli_dir.path().join("tampered.zip");
    let mut corrupt = archive.bytes.clone();
    if let Some(last) = corrupt.last_mut() {
        *last ^= 0xff;
    }
    fs::write(&bad_zip, &corrupt).expect("write bad zip");
    let bad_out = Command::new(env!("CARGO_BIN_EXE_consolebook-server"))
        .args(["export", "pdf"])
        .arg(&bad_zip)
        .arg("--output")
        .arg(cli_dir.path().join("bad-out"))
        .output()
        .expect("run bad cli");
    assert!(
        !bad_out.status.success(),
        "tampered archive must fail closed"
    );
}
