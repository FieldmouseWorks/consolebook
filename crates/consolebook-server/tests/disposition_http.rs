//! HTTP adapter tests for operator disposition execution, candidate listing,
//! run history, and recovery retry (#290; ADR 0030). Every fixture is invented.

use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, COOKIE};
use axum::http::{Request, StatusCode};
use consolebook_server::backup_copy::BackupSettings;
use consolebook_server::capabilities::RoleBundle;
use consolebook_server::data_dir::DataDir;
use consolebook_server::draft_content::{self, DraftContent, NarrativeEntry, RatingEntry};
use consolebook_server::http::{self, AppState};
use consolebook_server::programs::{
    self, AnchorDef, CompetencyDef, FormCompetencyDef, FormDef, NarrativeDef, PolicyDef,
    RecordType, ScaleDef, ScaleKind, VersionContent,
};
use consolebook_server::retention::{
    self, PolicyInput, RecordClass, RetentionAction, RetentionTrigger,
};
use consolebook_server::training_sessions::{self, Disposition, SessionInput};
use consolebook_server::{
    assignments, enrollments, evaluation_drafts, finalization, setup, storage,
};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

mod support;

const OPEN_POLICY: PolicyDef = PolicyDef {
    review_approved: false,
    required_narratives: false,
    ratings_complete: false,
};

async fn send(
    app: axum::Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(COOKIE, format!("{}={cookie}", http::SESSION_COOKIE));
    let payload = match body {
        Some(json) => {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .oneshot(builder.body(payload).expect("req"))
        .await
        .expect("resp");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("json")
    };
    (status, val)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn disposition_http_candidates_preview_execute_and_runs_enforce_authority() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = DataDir::new(tmp.path().join("data"));
    data_dir.ensure_layout().expect("layout");
    let pool = storage::open(&data_dir.database()).await.expect("open");
    let backups = BackupSettings {
        data_dir: data_dir.clone(),
        interval_hours: 24,
        keep: 5,
        copy_dir: None,
    };

    let code = setup::issue_setup_code(&pool)
        .await
        .expect("issue")
        .expect("uninitialized")
        .0;
    let admin_id = setup::initialize(
        &pool,
        &code.raw,
        "Invented Disposition County",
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
        "casey.coord",
        "Casey Coord",
        "",
        "",
        RoleBundle::Coordinator,
    )
    .await;
    let cto_id = support::user_with_role(
        &pool,
        admin_id,
        "jordan.cto",
        "Jordan CTO",
        "",
        "",
        RoleBundle::Trainer,
    )
    .await;
    let learner_id = support::user_with_role(
        &pool,
        admin_id,
        "riley.learner",
        "Riley Learner",
        "",
        "",
        RoleBundle::Trainee,
    )
    .await;

    let content = VersionContent {
        name: "Invented Academy".into(),
        label: "2026.1".into(),
        description: "Invented program.".into(),
        phases: Vec::new(),
        phase_transitions: Vec::new(),
        competencies: vec![CompetencyDef {
            category: "Calls".into(),
            name: "Call Interrogation".into(),
            description: "Obtains location.".into(),
            tasks: Vec::new(),
            citations: Vec::new(),
        }],
        rating_scales: vec![ScaleDef {
            name: "1-7".into(),
            kind: ScaleKind::AnchoredNumeric,
            min_value: Some(1),
            max_value: Some(7),
            anchors: vec![AnchorDef {
                value: 4,
                label: "Acceptable".into(),
                definition: "Meets standard.".into(),
            }],
        }],
        rating_modifiers: Vec::new(),
        evaluation_forms: vec![FormDef {
            record_type: RecordType::DailyReport,
            name: "Daily Observation Report".into(),
            instructions: "Rate observed shift.".into(),
            competencies: vec![FormCompetencyDef {
                competency: "Call Interrogation".into(),
                rating_scale: "1-7".into(),
            }],
            narratives: vec![NarrativeDef {
                prompt: "Summary".into(),
                required: false,
            }],
        }],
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
        .expect("enroll");
    assignments::create(&pool, admin_id, enrollment_id, cto_id)
        .await
        .expect("call")
        .expect("assign");

    let session_id = training_sessions::create(
        &pool,
        cto_id,
        enrollment_id,
        &SessionInput {
            business_date: "2026-01-05".into(),
            timezone: "America/Chicago".into(),
            local_start: "2026-01-05T08:00".into(),
            local_end: Some("2026-01-05T16:00".into()),
            disposition: Some(Disposition::Completed),
            phase_id: None,
            trainer_user_ids: vec![cto_id],
        },
    )
    .await
    .expect("call")
    .expect("session");
    let record_id = evaluation_drafts::create(&pool, cto_id, session_id, None)
        .await
        .expect("call")
        .expect("draft");
    let ws = evaluation_drafts::workspace(&pool, cto_id, record_id)
        .await
        .expect("call")
        .expect("ws");
    let rev = draft_content::save(
        &pool,
        cto_id,
        record_id,
        ws.detail.revision,
        &DraftContent {
            ratings: vec![RatingEntry {
                form_competency_id: ws.form.competencies[0].form_competency_id,
                value: Some(4),
                not_observed: false,
                modifier_ids: Vec::new(),
            }],
            narratives: vec![NarrativeEntry {
                form_narrative_id: ws.form.narratives[0].form_narrative_id,
                text: "Invented shift note to purge.".into(),
            }],
        },
    )
    .await
    .expect("call")
    .expect("save");
    finalization::finalize(&pool, coordinator_id, record_id, rev)
        .await
        .expect("call")
        .expect("finalize");

    // Configure immediate (0-day) destroy policy for daily_report so the record
    // is eligible immediately at wall-clock time without mutating timestamps.
    retention::set_authority(&pool, admin_id, admin_id, true, "Invented custodian")
        .await
        .expect("call")
        .expect("grant retention");
    retention::create_policy(
        &pool,
        admin_id,
        &PolicyInput {
            record_class: RecordClass::DailyReport,
            expected_current_id: None,
            authority: "INVENTED-DISP-0D".into(),
            retention_trigger: RetentionTrigger::FinalizedAt,
            retention_days: 0,
            action: RetentionAction::Destroy,
            reason: "Invented immediate eligibility for HTTP test".into(),
        },
    )
    .await
    .expect("call")
    .expect("policy");

    let app = http::router(AppState::new(pool.clone()).with_backups(backups));
    let coord_cookie = support::login(app.clone(), "casey.coord", support::password()).await;

    // Without execute_disposition authority, candidates & runs return 403.
    let (status, body) = send(
        app.clone(),
        "GET",
        "/api/retention/disposition/candidates",
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "capability_required");

    let (status, _) = send(
        app.clone(),
        "GET",
        "/api/retention/disposition/runs",
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Grant execute_disposition to coordinator (who does NOT hold manage_retention).
    retention::set_disposition_authority(
        &pool,
        admin_id,
        coordinator_id,
        true,
        "Invented executor",
    )
    .await
    .expect("call")
    .expect("grant disp");

    let (status, candidates) = send(
        app.clone(),
        "GET",
        "/api/retention/disposition/candidates",
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(candidates.as_array().expect("array").len(), 1);
    assert_eq!(candidates[0]["id"], record_id);

    // Preview over HTTP.
    let (status, preview) = send(
        app.clone(),
        "POST",
        "/api/retention/disposition/preview",
        &coord_cookie,
        Some(serde_json::json!({ "record_ids": [record_id] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["eligible"], true, "preview: {preview:#}");

    // Tampered confirmation digest is refused with 409 stale_confirmation.
    let (status, stale) = send(
        app.clone(),
        "POST",
        "/api/retention/disposition/execute",
        &coord_cookie,
        Some(serde_json::json!({
            "record_ids": [record_id],
            "confirmation_digest": "0000000000000000000000000000000000000000000000000000000000000000",
            "expires_at": preview["expires_at"],
            "authority_reference": "INVENTED-DISP-0D",
            "reason_code": "scheduled_retention_elapsed",
            "retain_version_hashes": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stale["error"], "stale_confirmation");

    // Unconfigured backup layout fails closed with 503 backups_not_configured.
    let app_no_backups = http::router(AppState::new(pool.clone()));
    let (status, no_bak) = send(
        app_no_backups,
        "POST",
        "/api/retention/disposition/execute",
        &coord_cookie,
        Some(serde_json::json!({
            "record_ids": [record_id],
            "confirmation_digest": preview["confirmation_digest"],
            "expires_at": preview["expires_at"],
            "authority_reference": "INVENTED-DISP-0D",
            "reason_code": "scheduled_retention_elapsed",
            "retain_version_hashes": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(no_bak["error"], "backups_not_configured");

    // Confirmed execution over HTTP completes cleanly.
    let (status, exec_report) = send(
        app.clone(),
        "POST",
        "/api/retention/disposition/execute",
        &coord_cookie,
        Some(serde_json::json!({
            "record_ids": [record_id],
            "confirmation_digest": preview["confirmation_digest"],
            "expires_at": preview["expires_at"],
            "authority_reference": "INVENTED-DISP-0D",
            "reason_code": "scheduled_retention_elapsed",
            "retain_version_hashes": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "exec_report: {exec_report:#}");
    assert_eq!(exec_report["state"], "completed");
    let run_id = exec_report["run_id"].as_i64().expect("run_id");

    // Run history shows the completed run, and candidates is now empty.
    let (status, runs) = send(
        app.clone(),
        "GET",
        "/api/retention/disposition/runs",
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runs.as_array().expect("runs").len(), 1);
    assert_eq!(runs[0]["id"], run_id);
    assert_eq!(runs[0]["state"], "completed");
    assert_eq!(runs[0]["disposed_record_count"], 1);

    // Retrying a completed run refuses with 409 disposition_already_completed.
    let (status, retry_done) = send(
        app.clone(),
        "POST",
        &format!("/api/retention/disposition/runs/{run_id}/retry"),
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(retry_done["error"], "disposition_already_completed");

    // Retrying a nonexistent run refuses with 404 no_such_disposition_run.
    let (status, retry_missing) = send(
        app,
        "POST",
        "/api/retention/disposition/runs/99999/retry",
        &coord_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(retry_missing["error"], "no_such_disposition_run");
}
