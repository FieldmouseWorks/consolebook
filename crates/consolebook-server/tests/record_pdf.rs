//! Deterministic Typst PDF rendering for finalized evaluation records (#288; ADR 0031).
//! Every fixture is invented.

use std::fs;
use std::io::{Cursor, Read, Write};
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
use consolebook_server::record_pdf::{self, PdfRefusal, RecordFingerprints};
use consolebook_server::training_sessions::{self, Disposition, SessionInput};
use consolebook_server::{
    amendments, assignments, canonical, data_dir::DataDir, enrollments, evaluation_drafts,
    finalization, record_envelope, setup, storage, summaries,
};
use http_body_util::BodyExt;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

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

    async fn record_export_audit_count(&self, record_id: i64) -> i64 {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_event
             WHERE kind = 'record_exported'
               AND subject_kind = 'record'
               AND subject_id = ?1",
        )
        .bind(record_id)
        .fetch_one(&self.pool)
        .await
        .expect("audit count")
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
async fn renders_deterministic_immutable_pdfs_for_schema1_schema2_amended_weekly_and_pagination() {
    let fx = Fixture::new().await;

    // Supported Unicode (extended Latin, Greek, punctuation) + Typst markup
    // metacharacters + long multi-page narrative.
    let tricky_paragraph = "Invented shift notes with Typst chars: #heading $math$ @ref *bold* _italic_ `code` \\ <tag> /* comment */ — naïve café résumé, Ω, Δ, №, § 911.";
    let unbroken_run = "0".repeat(250);
    let long_narrative = format!(
        "{}\n\nUnbroken token test: {unbroken_run}",
        (1..=35)
            .map(|i| format!("Paragraph {i}: {tricky_paragraph}"))
            .collect::<Vec<_>>()
            .join("\n\n")
    );

    let (daily_id, daily_v1_id) = fx
        .create_finalized_daily("2026-06-01", &long_narrative)
        .await;

    // Repeated renders are byte-for-byte identical and paginate across multiple pages.
    let first = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("rendered");
    let second = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect("call")
        .expect("rendered");
    assert!(first.bytes.starts_with(b"%PDF-"));
    assert!(
        first.page_count >= 2,
        "long narrative must paginate across multiple pages, got {}",
        first.page_count
    );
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

    // Genuine schema-1 envelope (record_schema = 1, daily_reports absent) renders deterministically.
    let (v1_bytes, _, _): (Vec<u8>, String, String) = sqlx::query_as(
        "SELECT canonical_bytes, content_hash, chain_hash FROM evaluation_version WHERE id = ?1",
    )
    .bind(daily_v1_id)
    .fetch_one(&fx.pool)
    .await
    .expect("v1 row");
    let mut schema1_val: serde_json::Value = serde_json::from_slice(&v1_bytes).expect("json");
    let obj = schema1_val.as_object_mut().expect("object");
    obj.remove("daily_reports");
    obj.get_mut("record")
        .and_then(serde_json::Value::as_object_mut)
        .expect("record")
        .insert("record_schema".into(), serde_json::json!(1));
    let schema1_canonical = canonical::canonical_bytes(&schema1_val).expect("canonical");
    let schema1_env = record_envelope::parse(&schema1_canonical).expect("schema 1 envelope");
    assert_eq!(schema1_env.record.record_schema, 1);
    let schema1_fp = RecordFingerprints {
        content_hash: canonical::content_hash_hex(&schema1_canonical),
        chain_hash: canonical::chain_hash_hex(None, &schema1_canonical).expect("chain"),
    };
    let schema1_doc = record_pdf::render_envelope_detailed(&schema1_env, &schema1_fp)
        .expect("call")
        .expect("rendered schema 1");
    assert!(schema1_doc.bytes.starts_with(b"%PDF-"));
    assert!(schema1_doc.page_count >= 2);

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
async fn pdf_authorization_auditing_unsupported_glyphs_and_offline_cli() {
    let fx = Fixture::new().await;
    let (daily_id, _) = fx
        .create_finalized_daily("2026-06-02", "Invented shift narrative for HTTP and CLI.")
        .await;

    assert_eq!(fx.record_export_audit_count(daily_id).await, 0);

    // Outsider is refused (403) and produces no audit event.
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
    assert_eq!(fx.record_export_audit_count(daily_id).await, 0);

    // Missing version / missing record return 404 and produce no audit event.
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
    assert_eq!(fx.record_export_audit_count(daily_id).await, 0);

    // Trainee downloads their own finalized record PDF -> 200 OK + audited once.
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
    assert_eq!(
        fx.record_export_audit_count(daily_id).await,
        1,
        "successful PDF download must record one record_exported audit event"
    );

    // Unsupported script (outside bundled font coverage) fails closed with 422
    // rather than silently emitting missing-glyph boxes, and writes no audit event.
    let (uncovered_id, _) = fx
        .create_finalized_daily("2026-06-03", "Invented note with CJK: 日本語.")
        .await;
    let uncovered_resp = fx
        .app()
        .oneshot(
            Request::get(format!("/api/drafts/{uncovered_id}/versions/1/pdf"))
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(uncovered_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        fx.record_export_audit_count(uncovered_id).await,
        0,
        "refused unsupported-glyph render must not be audited"
    );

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
        "cli failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let cli_pdf = fs::read(out_dir.join(format!("consolebook-record-{daily_id}-v1.pdf")))
        .expect("read cli pdf");
    assert_eq!(
        cli_pdf, http_bytes,
        "offline CLI export pdf must match HTTP PDF byte-for-byte"
    );

    // Valid ZIP archive whose internal record.json was altered (valid ZIP CRC,
    // mismatched content_hash) must be refused before rendering.
    let tampered_zip = cli_dir.path().join("tampered-content.zip");
    fs::write(&tampered_zip, repack_with_altered_record(&archive.bytes)).expect("write tampered");
    let bad_out = Command::new(env!("CARGO_BIN_EXE_consolebook-server"))
        .args(["export", "pdf"])
        .arg(&tampered_zip)
        .arg("--output")
        .arg(cli_dir.path().join("bad-out"))
        .output()
        .expect("run bad cli");
    assert!(
        !bad_out.status.success(),
        "valid ZIP with altered record.json must fail closed"
    );

    // Malformed archive whose narrative contains a sentinel token must fail
    // closed WITHOUT echoing the sentinel into stdout or stderr logs.
    let sentinel = "INVENTED-UNLOGGED-NARRATIVE-MARKER-9417";
    let malformed_zip = cli_dir.path().join("malformed-narrative.zip");
    fs::write(
        &malformed_zip,
        repack_with_malformed_narrative(&archive.bytes, sentinel),
    )
    .expect("write malformed");
    let malformed_out = Command::new(env!("CARGO_BIN_EXE_consolebook-server"))
        .args(["export", "pdf"])
        .arg(&malformed_zip)
        .arg("--output")
        .arg(cli_dir.path().join("malformed-out"))
        .output()
        .expect("run malformed cli");
    assert!(
        !malformed_out.status.success(),
        "malformed narrative archive must fail closed"
    );
    let combined_log = format!(
        "{}\n{}",
        String::from_utf8_lossy(&malformed_out.stdout),
        String::from_utf8_lossy(&malformed_out.stderr)
    );
    assert!(
        !combined_log.contains(sentinel),
        "CLI error output must never disclose record content: {combined_log}"
    );

    // Valid archive containing unsupported characters (outside bundled fonts)
    // must fail closed and never emit reversible U+XXXX codepoints or the raw
    // characters into CLI output.
    let uncovered_archive = record_export::export_at(
        &fx.pool,
        fx.cto_id,
        Scope::Record {
            record_id: uncovered_id,
        },
        1_788_289_200,
    )
    .await
    .expect("call")
    .expect("export uncovered");
    let uncovered_zip = cli_dir.path().join("uncovered.zip");
    fs::write(&uncovered_zip, &uncovered_archive.bytes).expect("write uncovered");
    let uncovered_cli = Command::new(env!("CARGO_BIN_EXE_consolebook-server"))
        .args(["export", "pdf"])
        .arg(&uncovered_zip)
        .arg("--output")
        .arg(cli_dir.path().join("uncovered-out"))
        .output()
        .expect("run uncovered cli");
    assert!(
        !uncovered_cli.status.success(),
        "archive with unsupported glyphs must fail closed"
    );
    let uncovered_log = format!(
        "{}\n{}",
        String::from_utf8_lossy(&uncovered_cli.stdout),
        String::from_utf8_lossy(&uncovered_cli.stderr)
    );
    assert!(
        !uncovered_log.contains("日本語") && !uncovered_log.contains("U+"),
        "CLI refusal must report counts only, never characters or reversible codepoints: {uncovered_log}"
    );

    // Wide unbroken trainee name (including NBSP-joined wide letters), 50-digit
    // finalizer, wide session phase & trainer names, and 80-W competency category
    // must all wrap cleanly with zero text-run overlap or page overflow (enforced
    // geometrically by world.rs::check_horizontal_bounds).
    let (v1_bytes, _, _): (Vec<u8>, String, String) = sqlx::query_as(
        "SELECT canonical_bytes, content_hash, chain_hash FROM evaluation_version
         WHERE evaluation_record_id = ?1 AND version_number = 1",
    )
    .bind(daily_id)
    .fetch_one(&fx.pool)
    .await
    .expect("v1 bytes");
    let mut wide_val: serde_json::Value = serde_json::from_slice(&v1_bytes).expect("json");
    wide_val["trainee"]["display_name"] =
        serde_json::json!(format!("{}\u{00A0}{}", "W".repeat(12), "W".repeat(12)));
    wide_val["finalization"]["finalized_by"]["display_name"] = serde_json::json!("0".repeat(50));
    wide_val["sessions"][0]["phase"] = serde_json::json!({
        "name": "W".repeat(23),
        "presentation_number": 1
    });
    wide_val["sessions"][0]["trainers"][0]["display_name"] = serde_json::json!("M".repeat(14));
    wide_val["content"]["ratings"][0]["competency"]["category"] = serde_json::json!("W".repeat(80));
    let wide_canonical = canonical::canonical_bytes(&wide_val).expect("canonical");
    let wide_env = record_envelope::parse(&wide_canonical).expect("wide envelope");
    let wide_fp = RecordFingerprints {
        content_hash: canonical::content_hash_hex(&wide_canonical),
        chain_hash: canonical::chain_hash_hex(None, &wide_canonical).expect("chain"),
    };
    let wide_doc = record_pdf::render_envelope_detailed(&wide_env, &wide_fp)
        .expect("wide adjacent metadata, session, and category fields must render without overlap")
        .expect("rendered");
    assert!(wide_doc.bytes.starts_with(b"%PDF-"));
}

#[tokio::test]
async fn disposed_record_pdf_never_discloses_existence_to_unauthorized_callers() {
    let fx = Fixture::new().await;

    // Seed a real disposed-record tombstone directly on the trainee's enrollment
    // (record_id = 777, version_count = 2) to test all three authorization/version outcomes.
    let policy_id: i64 = sqlx::query_scalar(
        "INSERT INTO retention_policy
            (record_class, version_number, authority, retention_trigger, retention_days, action, reason, created_by, created_at)
         VALUES ('daily_report', 1, 'Invented schedule', 'finalized_at', 30, 'destroy', 'Invented test schedule', ?1, 1700000000)
         RETURNING id",
    )
    .bind(fx.coordinator_id)
    .fetch_one(&fx.pool)
    .await
    .expect("policy");
    let run_id: i64 = sqlx::query_scalar(
        "INSERT INTO disposition_run
            (actor_user_id, confirmation_digest, authority_reference, reason_code, method, state, started_at, completed_at)
         VALUES (?1, '0000000000000000000000000000000000000000000000000000000000000000', 'Invented schedule', 'scheduled_retention_elapsed', 'lawful_destruction', 'completed', 1700000000, 1700000001)
         RETURNING id",
    )
    .bind(fx.coordinator_id)
    .fetch_one(&fx.pool)
    .await
    .expect("run");
    sqlx::query(
        "INSERT INTO disposition_event
            (disposition_run_id, evaluation_record_id, enrollment_id, record_class,
             record_policy_id, version_count, earliest_finalized_at, latest_finalized_at,
             hashes_retained, actor_user_id, authority_reference, reason_code, method, outcome, disposed_at)
         VALUES (?1, 777, ?2, 'daily_report', ?3, 2, 1690000000, 1690000100, 1, ?4, 'Invented schedule', 'scheduled_retention_elapsed', 'lawful_destruction', 'disposed', 1700000001)",
    )
    .bind(run_id)
    .bind(fx.enrollment_id)
    .bind(policy_id)
    .bind(fx.coordinator_id)
    .execute(&fx.pool)
    .await
    .expect("disposition event");

    // Unauthorized caller gets 404 no_such_record (identical to nonexistent ID 888).
    let outsider_cookie = fx.cookie_header("sam.outsider").await;
    let unauth = fx
        .app()
        .oneshot(
            Request::get("/api/drafts/777/versions/1/pdf")
                .header(COOKIE, &outsider_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(unauth.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        record_pdf::render_version(&fx.pool, fx.outsider_id, 777, 1)
            .await
            .expect("call"),
        Err(PdfRefusal::NoSuchRecord)
    );

    // Authorized caller (trainee) gets 410 Gone for version 1..=2 and 404 for version 3.
    let trainee_cookie = fx.cookie_header("riley.trainee").await;
    let gone = fx
        .app()
        .oneshot(
            Request::get("/api/drafts/777/versions/2/pdf")
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(gone.status(), StatusCode::GONE);

    let out_of_range = fx
        .app()
        .oneshot(
            Request::get("/api/drafts/777/versions/3/pdf")
                .header(COOKIE, &trainee_cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(out_of_range.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stored_hash_and_envelope_identity_corruption_fails_closed() {
    let fx = Fixture::new().await;
    let (daily_id, _) = fx
        .create_finalized_daily(
            "2026-06-04",
            "Invented shift narrative for corruption check.",
        )
        .await;

    // Drop the immutability trigger inside this isolated test DB so we can simulate
    // direct out-of-band storage corruption on chain_hash and envelope identity.
    sqlx::query("DROP TRIGGER IF EXISTS evaluation_version_no_update")
        .execute(&fx.pool)
        .await
        .expect("drop trigger");

    // 1. Corrupt chain_hash while leaving content_hash & canonical_bytes intact.
    sqlx::query(
        "UPDATE evaluation_version
         SET chain_hash = 'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff'
         WHERE evaluation_record_id = ?1 AND version_number = 1",
    )
    .bind(daily_id)
    .execute(&fx.pool)
    .await
    .expect("corrupt chain_hash");
    let err = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect_err("corrupt chain_hash must fail closed");
    assert!(
        err.to_string().contains("chain_hash"),
        "expected chain_hash error, got: {err}"
    );
    assert_eq!(fx.record_export_audit_count(daily_id).await, 0);

    // 2. Replace canonical_bytes with a valid envelope claiming a different record.id
    //    and recomputed matching hashes — identity mismatch must still fail closed.
    let (raw,): (Vec<u8>,) = sqlx::query_as(
        "SELECT canonical_bytes FROM evaluation_version
         WHERE evaluation_record_id = ?1 AND version_number = 1",
    )
    .bind(daily_id)
    .fetch_one(&fx.pool)
    .await
    .expect("raw");
    let mut val: serde_json::Value = serde_json::from_slice(&raw).expect("json");
    val["record"]["id"] = serde_json::json!(daily_id + 100);
    let mismatched = canonical::canonical_bytes(&val).expect("canonical");
    let new_content = canonical::content_hash_hex(&mismatched);
    let new_chain = canonical::chain_hash_hex(None, &mismatched).expect("chain");
    sqlx::query(
        "UPDATE evaluation_version
         SET canonical_bytes = ?1, content_hash = ?2, chain_hash = ?3
         WHERE evaluation_record_id = ?4 AND version_number = 1",
    )
    .bind(&mismatched)
    .bind(&new_content)
    .bind(&new_chain)
    .bind(daily_id)
    .execute(&fx.pool)
    .await
    .expect("corrupt identity");
    let id_err = record_pdf::render_version(&fx.pool, fx.cto_id, daily_id, 1)
        .await
        .expect_err("mismatched envelope identity must fail closed");
    assert!(
        id_err.to_string().contains("identity"),
        "expected identity mismatch error, got: {id_err}"
    );

    // 3. Successor version v2 must fail closed when its linked predecessor v1's
    //    stored content_hash has been corrupted, even though v2's own row and
    //    embedded predecessor_content_hash remain internally consistent.
    let (amended_id, _) = fx
        .create_finalized_daily("2026-06-05", "Invented v1 narrative.")
        .await;
    amendments::open(&fx.pool, fx.coordinator_id, amended_id, "Invented fix.")
        .await
        .expect("call")
        .expect("amend");
    let ws = evaluation_drafts::workspace(&fx.pool, fx.cto_id, amended_id)
        .await
        .expect("call")
        .expect("ws");
    let rev2 = draft_content::save(
        &fx.pool,
        fx.cto_id,
        amended_id,
        ws.detail.revision,
        &DraftContent {
            ratings: vec![RatingEntry {
                form_competency_id: ws.form.competencies[0].form_competency_id,
                value: Some(5),
                not_observed: false,
                modifier_ids: Vec::new(),
            }],
            narratives: vec![NarrativeEntry {
                form_narrative_id: ws.form.narratives[0].form_narrative_id,
                text: "Invented v2 narrative.".into(),
            }],
        },
    )
    .await
    .expect("call")
    .expect("save v2");
    finalization::finalize(&fx.pool, fx.coordinator_id, amended_id, rev2)
        .await
        .expect("call")
        .expect("finalize v2");

    sqlx::query(
        "UPDATE evaluation_version
         SET content_hash = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
         WHERE evaluation_record_id = ?1 AND version_number = 1",
    )
    .bind(amended_id)
    .execute(&fx.pool)
    .await
    .expect("corrupt v1 content_hash");

    let succ_err = record_pdf::render_version(&fx.pool, fx.cto_id, amended_id, 2)
        .await
        .expect_err("v2 must fail closed when linked predecessor v1 content_hash is corrupt");
    assert!(
        succ_err.to_string().contains("predecessor"),
        "expected predecessor mismatch error, got: {succ_err}"
    );
    assert_eq!(fx.record_export_audit_count(amended_id).await, 0);
}

/// Repacks an export archive with a malformed `content.narratives` element
/// carrying `sentinel`, exercising parser failure without leaking record prose.
fn repack_with_malformed_narrative(original: &[u8], sentinel: &str) -> Vec<u8> {
    let mut reader = ZipArchive::new(Cursor::new(original)).expect("read zip");
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut out);
        for i in 0..reader.len() {
            let mut file = reader.by_index(i).expect("entry");
            let name = file.name().expect("name").into_owned();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).expect("read");
            if name.ends_with("/record.json") {
                let mut val: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
                val["content"]["narratives"] = serde_json::json!([sentinel]);
                bytes = serde_json::to_vec(&val).expect("vec");
            }
            writer
                .start_file(&name, SimpleFileOptions::default())
                .expect("start");
            writer.write_all(&bytes).expect("write");
        }
        writer.finish().expect("finish");
    }
    out.into_inner()
}

/// Repacks an export archive as a structurally valid ZIP whose `record.json`
/// has one character altered inside the narrative (so ZIP CRCs are valid,
/// testing content-hash verification rather than container damage).
fn repack_with_altered_record(original: &[u8]) -> Vec<u8> {
    let mut reader = ZipArchive::new(Cursor::new(original)).expect("read zip");
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut out);
        for i in 0..reader.len() {
            let mut file = reader.by_index(i).expect("entry");
            let name = file.name().expect("name").into_owned();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).expect("read");
            if name.ends_with("/record.json") {
                let text = String::from_utf8(bytes).expect("utf8");
                bytes = text.replace("Invented", "Altered!").into_bytes();
            }
            writer
                .start_file(&name, SimpleFileOptions::default())
                .expect("start");
            writer.write_all(&bytes).expect("write");
        }
        writer.finish().expect("finish");
    }
    out.into_inner()
}
