//! Golden trainee-packet archives, committed as bytes (#64, ADR 0030 §10).
//! The version-1 archive was produced by the format-version-1 build before
//! format version 2 existed, proving backward compatibility against real v1
//! output. The version-2 archives pin the disposition-aware shapes: mixed
//! retained/summary/disposed with a policy boundary, fully disposed with
//! retained enrollment/signoff history, and policy-boundary-only. Never
//! regenerate a committed file to make a test pass.

use consolebook_server::disposition_evidence::verify::{
    BoundaryCheckpointVerdict, DisposedEntryVerdict,
};
use consolebook_server::export_verify::{self, ArchiveContentStatus, ArchiveKind, ArchiveReport};
use consolebook_server::record_export::{ARCHIVE_MANIFEST_PATH, DISPOSITION_EVIDENCE_PATH};
use consolebook_server::trainee_packet;

use super::*;

const GOLDEN_V1: &[u8] = include_bytes!("../fixtures/trainee-packet-v1.zip");
const GOLDEN_V2_MIXED: &[u8] = include_bytes!("../fixtures/trainee-packet-v2-mixed.zip");
const GOLDEN_V2_FULLY_DISPOSED: &[u8] =
    include_bytes!("../fixtures/trainee-packet-v2-fully-disposed.zip");
const GOLDEN_V2_BOUNDARY_ONLY: &[u8] =
    include_bytes!("../fixtures/trainee-packet-v2-boundary-only.zip");

const REGENERATE_ENV: &str = "CONSOLEBOOK_REGENERATE_GOLDEN";

/// Writes the three version-2 golden packet archives from the invented fixture.
/// Legitimate only when they do not exist yet; refuses to overwrite.
#[tokio::test]
#[ignore = "writes new golden archives; only with a new format_version"]
async fn regenerate_v2() {
    if std::env::var(REGENERATE_ENV).as_deref() != Ok("1") {
        println!("skipped: set {REGENERATE_ENV}=1 to write golden archives");
        return;
    }
    let dir = format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let mixed_path = format!("{dir}/trainee-packet-v2-mixed.zip");
    let full_path = format!("{dir}/trainee-packet-v2-fully-disposed.zip");
    let boundary_path = format!("{dir}/trainee-packet-v2-boundary-only.zip");
    for path in [&mixed_path, &full_path, &boundary_path] {
        assert!(
            !std::path::Path::new(path).exists(),
            "{path} exists; a golden archive is never regenerated"
        );
    }

    // 1. Mixed packet + boundary-only packet (on other_enrollment_id).
    let fx = PacketDispFixture::new().await;
    let (_, meta_policy_id) = fx.set_destroy_policies().await;
    let (_, daily_vid, _) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-01",
            "Invented golden retained daily report.",
            Some("Invented golden retained acknowledgment."),
            Some("Invented golden retained amendment."),
        )
        .await;
    fx.create_finalized_weekly_summary(
        fx.enrollment_id,
        &[daily_vid],
        "Invented golden retained weekly summary.",
    )
    .await;
    let (hashed, _, fin_hashed) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-02",
            "Invented golden disposed hashed daily.",
            Some(""),
            None,
        )
        .await;
    let (unhashed, _, fin_unhashed) = fx
        .create_finalized_daily(
            fx.enrollment_id,
            "2026-06-03",
            "Invented golden disposed unhashed daily.",
            None,
            None,
        )
        .await;
    let evaluated_at = fin_hashed.max(fin_unhashed) + 31 * SECONDS_PER_DAY;
    fx.dispose_records(vec![hashed], evaluated_at, true).await;
    fx.dispose_records(vec![unhashed], evaluated_at + 10, false)
        .await;
    fx.insert_boundary_checkpoint(meta_policy_id, evaluated_at + 20)
        .await;
    let exported_at = evaluated_at + 100;

    let mixed = trainee_packet::export_at(&fx.pool, fx.trainee_id, fx.enrollment_id, exported_at)
        .await
        .expect("call")
        .expect("mixed");
    std::fs::write(&mixed_path, &mixed.bytes).expect("write mixed");

    let boundary =
        trainee_packet::export_at(&fx.pool, fx.admin_id, fx.other_enrollment_id, exported_at)
            .await
            .expect("call")
            .expect("boundary");
    std::fs::write(&boundary_path, &boundary.bytes).expect("write boundary");

    // 2. Fully disposed packet on a separate fixture.
    let fx2 = PacketDispFixture::new().await;
    fx2.set_destroy_policies().await;
    let (d1, d1_vid, f1) = fx2
        .create_finalized_daily(
            fx2.enrollment_id,
            "2026-06-04",
            "Invented golden fully-disposed daily.",
            Some(""),
            None,
        )
        .await;
    let (s1, f2) = fx2
        .create_finalized_weekly_summary(
            fx2.enrollment_id,
            &[d1_vid],
            "Invented golden fully-disposed summary.",
        )
        .await;
    let eval2 = f1.max(f2) + 31 * SECONDS_PER_DAY;
    fx2.dispose_records(vec![d1, s1], eval2, true).await;
    let full = trainee_packet::export_at(&fx2.pool, fx2.trainee_id, fx2.enrollment_id, eval2 + 100)
        .await
        .expect("call")
        .expect("full");
    std::fs::write(&full_path, &full.bytes).expect("write full");
}

fn verified(bytes: &[u8]) -> ArchiveReport {
    let report = export_verify::verify_archive(bytes);
    assert!(report.verified(), "{report:#?}");
    assert_eq!(report.kind, Some(ArchiveKind::TraineePacket));
    assert_eq!(report.documents.len(), 4);
    report
}

#[test]
fn golden_v1_packet_verifies_without_disposition_evidence() {
    let report = verified(GOLDEN_V1);
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::RetainedContentOnly
    );
    assert_eq!(report.units.len(), 2);
    assert!(report.disposition.is_none());

    let listed = entries(GOLDEN_V1);
    let manifest: serde_json::Value = serde_json::from_slice(&listed[0].1).expect("json");
    assert_eq!(manifest["format_version"], 1);
    assert!(manifest.get("disposition_evidence").is_none());
}

#[test]
fn golden_v2_mixed_packet_verifies_retained_and_disposed_apart() {
    let report = verified(GOLDEN_V2_MIXED);
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::MixedRetainedAndDisposed
    );
    assert_eq!(report.units.len(), 3);
    let disp = report.disposition.as_ref().expect("disposition report");
    assert_eq!(disp.dispositions.len(), 2);
    assert!(
        disp.dispositions
            .iter()
            .any(|d| d.verdict == DisposedEntryVerdict::DisposedHashContinuityOnly)
    );
    assert!(
        disp.dispositions
            .iter()
            .any(|d| d.verdict == DisposedEntryVerdict::DisposedContentAndHashesUnavailable)
    );
    assert_eq!(disp.boundary_checkpoints.len(), 1);
    assert_eq!(
        disp.boundary_checkpoints[0].verdict,
        BoundaryCheckpointVerdict::IntentionalPolicyBoundary
    );
}

#[test]
fn golden_v2_fully_disposed_packet_verifies_honestly() {
    let report = verified(GOLDEN_V2_FULLY_DISPOSED);
    assert_eq!(report.content_status(), ArchiveContentStatus::FullyDisposed);
    assert_eq!(report.units.len(), 0);
    let disp = report.disposition.as_ref().expect("disposition report");
    assert_eq!(disp.dispositions.len(), 2);
    assert_eq!(disp.boundary_checkpoints.len(), 0);
}

#[test]
fn golden_v2_boundary_only_packet_verifies_honestly() {
    let report = verified(GOLDEN_V2_BOUNDARY_ONLY);
    assert_eq!(
        report.content_status(),
        ArchiveContentStatus::PolicyBoundaryOnly
    );
    assert_eq!(report.units.len(), 0);
    let disp = report.disposition.as_ref().expect("disposition report");
    assert_eq!(disp.dispositions.len(), 0);
    assert_eq!(disp.boundary_checkpoints.len(), 1);
}

#[test]
fn tampering_any_golden_packet_fails_verification() {
    for golden in [
        GOLDEN_V1,
        GOLDEN_V2_MIXED,
        GOLDEN_V2_FULLY_DISPOSED,
        GOLDEN_V2_BOUNDARY_ONLY,
    ] {
        let mut listed = entries(golden);
        // Flip one byte in the last entry (a document or disposition/evidence.json).
        let last = listed.last_mut().expect("entry");
        let last_name = last.0.clone();
        last.1.push(b' ');
        let tampered = repack(&listed);
        let report = export_verify::verify_archive(&tampered);
        assert!(
            !report.verified(),
            "tampered {last_name} unexpectedly verified"
        );
        assert_eq!(report.content_status(), ArchiveContentStatus::Failed);
    }

    // Verify manifest is canonical in v2 goldens and evidence path is exact.
    let listed = entries(GOLDEN_V2_MIXED);
    assert_eq!(listed[0].0, ARCHIVE_MANIFEST_PATH);
    assert_eq!(listed.last().expect("last").0, DISPOSITION_EVIDENCE_PATH);
}
