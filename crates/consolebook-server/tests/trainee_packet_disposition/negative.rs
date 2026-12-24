//! Negative verification fixtures for trainee packet format version 2 and
//! legacy version 1 compatibility (ADR 0030 §10; #64).

use consolebook_server::canonical;
use consolebook_server::export_verify::{self, ArchiveContentStatus, Finding};
use consolebook_server::record_export::{ARCHIVE_MANIFEST_PATH, DISPOSITION_EVIDENCE_PATH};
use consolebook_server::trainee_packet::{
    AcknowledgmentDoc, Actor, AmendmentDoc, PACKET_FORMAT, PACKET_FORMAT_VERSION, PacketManifest,
};

use super::*;

const GOLDEN_V1: &[u8] = include_bytes!("../fixtures/trainee-packet-v1.zip");
const GOLDEN_V2_MIXED: &[u8] = include_bytes!("../fixtures/trainee-packet-v2-mixed.zip");

fn update_entry_and_manifest_hash(
    listed: &[(String, Vec<u8>)],
    target_path: &str,
    new_bytes: &[u8],
) -> Vec<u8> {
    let new_hash = canonical::content_hash_hex(new_bytes);
    let updated: Vec<(String, Vec<u8>)> = listed
        .iter()
        .map(|(name, data)| {
            if name == target_path {
                (name.clone(), new_bytes.to_vec())
            } else if name == ARCHIVE_MANIFEST_PATH {
                let m = edit_json(data, |manifest| {
                    if target_path == DISPOSITION_EVIDENCE_PATH {
                        manifest["disposition_evidence"]["sha256"] = serde_json::json!(new_hash);
                    } else if let Some(docs) = manifest["documents"].as_array_mut() {
                        for doc in docs {
                            if doc["path"].as_str() == Some(target_path) {
                                doc["sha256"] = serde_json::json!(new_hash);
                            }
                        }
                    }
                });
                (name.clone(), m)
            } else {
                (name.clone(), data.clone())
            }
        })
        .collect();
    repack(&updated)
}

#[test]
fn v1_packet_rejects_unlisted_disposition_evidence_and_unknown_manifest_field() {
    let v2_listed = entries(GOLDEN_V2_MIXED);
    let ev_bytes = v2_listed
        .iter()
        .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
        .expect("ev")
        .1
        .clone();

    let mut v1_with_extra = entries(GOLDEN_V1);
    v1_with_extra.push((DISPOSITION_EVIDENCE_PATH.to_owned(), ev_bytes.clone()));
    let report = export_verify::verify_archive(&repack(&v1_with_extra));
    assert!(!report.verified());
    assert!(report.findings.contains(&Finding::UnlistedEntry {
        path: DISPOSITION_EVIDENCE_PATH.to_owned()
    }));

    let v1_listed = entries(GOLDEN_V1);
    let bad_manifest = with_manifest(&v1_listed, |m| {
        m["disposition_evidence"] = serde_json::Value::Null;
    });
    let report = export_verify::verify_archive(&bad_manifest);
    assert!(!report.verified());
    assert!(
        report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::ArchiveManifestUnreadable { .. })),
        "{report:#?}"
    );
}

#[test]
fn unsupported_packet_format_version_is_refused() {
    let listed = entries(GOLDEN_V2_MIXED);
    let future = with_manifest(&listed, |m| {
        m["format_version"] = serde_json::json!(PACKET_FORMAT_VERSION + 1);
    });
    let report = export_verify::verify_archive(&future);
    assert!(!report.verified());
    assert!(report.findings.contains(&Finding::UnsupportedFormat {
        format: PACKET_FORMAT.to_owned(),
        format_version: PACKET_FORMAT_VERSION + 1,
    }));
}

#[test]
fn missing_or_empty_disposition_evidence_fails_verification() {
    let listed = entries(GOLDEN_V2_MIXED);
    // Drop disposition/evidence.json while manifest still names it.
    let missing: Vec<(String, Vec<u8>)> = listed
        .iter()
        .filter(|(n, _)| n != DISPOSITION_EVIDENCE_PATH)
        .cloned()
        .collect();
    let report = export_verify::verify_archive(&repack(&missing));
    assert!(!report.verified());
    let disp = report.disposition.as_ref().expect("disp");
    assert!(disp.findings.contains(&Finding::MissingEntry {
        path: DISPOSITION_EVIDENCE_PATH.to_owned(),
    }));

    // Replace disposition/evidence.json with empty dispositions + empty checkpoints.
    let ev_raw = listed
        .iter()
        .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
        .expect("ev")
        .1
        .clone();
    let empty_ev = edit_json(&ev_raw, |doc| {
        doc["dispositions"] = serde_json::json!([]);
        doc["boundary_checkpoints"] = serde_json::json!([]);
    });
    let report = export_verify::verify_archive(&update_entry_and_manifest_hash(
        &listed,
        DISPOSITION_EVIDENCE_PATH,
        &empty_ev,
    ));
    assert!(!report.verified());
    assert!(
        report
            .disposition
            .as_ref()
            .expect("disp")
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentInvalid { .. })),
        "{report:#?}"
    );
}

#[test]
fn conflict_between_retained_unit_and_disposed_tombstone_is_rejected() {
    let listed = entries(GOLDEN_V2_MIXED);
    let manifest: PacketManifest = serde_json::from_slice(&listed[0].1).expect("manifest");
    let retained_record_id = manifest.units[0].record_id;
    let ev_raw = listed
        .iter()
        .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
        .expect("ev")
        .1
        .clone();
    let conflicting_ev = edit_json(&ev_raw, |doc| {
        doc["dispositions"][0]["evaluation_record_id"] = serde_json::json!(retained_record_id);
        // Keep dispositions sorted strictly ascending by evaluation_record_id.
        doc["dispositions"]
            .as_array_mut()
            .expect("arr")
            .sort_by_key(|e| e["evaluation_record_id"].as_i64().unwrap_or(0));
    });
    let report = export_verify::verify_archive(&update_entry_and_manifest_hash(
        &listed,
        DISPOSITION_EVIDENCE_PATH,
        &conflicting_ev,
    ));
    assert!(!report.verified());
    assert!(
        report
            .findings
            .contains(&Finding::DispositionRecordConflict {
                record_id: retained_record_id
            }),
        "{report:#?}"
    );
}

#[test]
fn tombstone_from_another_enrollment_is_rejected() {
    let listed = entries(GOLDEN_V2_MIXED);
    let ev_raw = listed
        .iter()
        .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
        .expect("ev")
        .1
        .clone();
    let wrong_enrollment_ev = edit_json(&ev_raw, |doc| {
        doc["dispositions"][0]["enrollment_id"] = serde_json::json!(9999);
    });
    let report = export_verify::verify_archive(&update_entry_and_manifest_hash(
        &listed,
        DISPOSITION_EVIDENCE_PATH,
        &wrong_enrollment_ev,
    ));
    assert!(!report.verified());
    assert!(
        report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentReference { path, .. } if path == DISPOSITION_EVIDENCE_PATH)),
        "{report:#?}"
    );
}

#[test]
fn stray_acknowledgment_or_amendment_for_disposed_record_is_rejected() {
    let listed = entries(GOLDEN_V2_MIXED);
    let manifest: PacketManifest = serde_json::from_slice(&listed[0].1).expect("manifest");
    let ev_raw = listed
        .iter()
        .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
        .expect("ev")
        .1
        .clone();
    let ev_val: serde_json::Value = serde_json::from_slice(&ev_raw).expect("json");
    let disposed_record_id = ev_val["dispositions"][0]["evaluation_record_id"]
        .as_i64()
        .expect("disposed id");

    // 1. Inject an acknowledgment referencing the disposed record.
    let mut acks: Vec<AcknowledgmentDoc> = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == "packet/acknowledgments.json")
            .expect("acks")
            .1,
    )
    .expect("parse acks");
    acks.push(AcknowledgmentDoc {
        record_id: disposed_record_id,
        version_number: 1,
        kind: consolebook_server::acknowledgments::AckKind::Acknowledged,
        response: String::new(),
        user: Actor {
            id: manifest.enrollment.trainee.id,
            display_name: manifest.enrollment.trainee.display_name.clone(),
        },
        recorded_by: Actor {
            id: manifest.enrollment.trainee.id,
            display_name: manifest.enrollment.trainee.display_name.clone(),
        },
        recorded_at: EXPORTED_AT - 10,
    });
    acks.sort_by_key(|a| (a.record_id, a.version_number));
    let report = export_verify::verify_archive(&update_entry_and_manifest_hash(
        &listed,
        "packet/acknowledgments.json",
        &canonical_json(&acks),
    ));
    assert!(!report.verified());
    assert!(
        report
            .documents
            .iter()
            .find(|d| d.path == "packet/acknowledgments.json")
            .expect("ack doc")
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentReference { .. })),
        "{report:#?}"
    );

    // 2. Inject an amendment referencing the disposed record.
    let mut amends: Vec<AmendmentDoc> = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == "packet/amendments.json")
            .expect("amends")
            .1,
    )
    .expect("parse amends");
    amends.push(AmendmentDoc {
        record_id: disposed_record_id,
        predecessor_version_number: 1,
        successor_version_number: None,
        reason: "Invented stray amendment on disposed record.".into(),
        opened_by: Actor {
            id: 1,
            display_name: "Casey Executor".into(),
        },
        opened_at: EXPORTED_AT - 10,
    });
    amends.sort_by_key(|a| (a.record_id, a.predecessor_version_number));
    let report = export_verify::verify_archive(&update_entry_and_manifest_hash(
        &listed,
        "packet/amendments.json",
        &canonical_json(&amends),
    ));
    assert!(!report.verified());
    assert!(
        report
            .documents
            .iter()
            .find(|d| d.path == "packet/amendments.json")
            .expect("amend doc")
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentReference { .. })),
        "{report:#?}"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn retained_weekly_summary_with_missing_or_disposed_or_mismatched_daily_link_fails() {
    let listed = entries(GOLDEN_V2_MIXED);
    let manifest: PacketManifest = serde_json::from_slice(&listed[0].1).expect("manifest");
    // Find the weekly summary unit (the one with a single version whose record_id != units[0].record_id).
    let summary_unit = manifest
        .units
        .iter()
        .find(|u| {
            let bytes = &listed
                .iter()
                .find(|(n, _)| n == &format!("{}/record.json", u.path))
                .expect("record.json")
                .1;
            let val: serde_json::Value = serde_json::from_slice(bytes).expect("json");
            val["form"]["record_type"] == "weekly_summary"
        })
        .expect("weekly summary unit");
    let summary_record_path = format!("{}/record.json", summary_unit.path);
    let summary_manifest_path = format!("{}/manifest.json", summary_unit.path);

    let ev_val: serde_json::Value = serde_json::from_slice(
        &listed
            .iter()
            .find(|(n, _)| n == DISPOSITION_EVIDENCE_PATH)
            .expect("ev")
            .1,
    )
    .expect("json");
    let disposed_id = ev_val["dispositions"][0]["evaluation_record_id"]
        .as_i64()
        .expect("disposed id");

    // Helper: rewrite the weekly summary's record.json, recompute its hashes
    // consistently in both unit manifest and root manifest, so ONLY the
    // summary->daily dependency check can catch the broken link!
    let rewrite_summary_link = |record_id: i64, version_number: i64, content_hash: String| {
        let orig_rec = listed
            .iter()
            .find(|(n, _)| n == &summary_record_path)
            .expect("rec")
            .1
            .clone();
        let new_rec = edit_json(&orig_rec, |env| {
            env["daily_reports"][0]["record_id"] = serde_json::json!(record_id);
            env["daily_reports"][0]["version_number"] = serde_json::json!(version_number);
            env["daily_reports"][0]["content_hash"] = serde_json::json!(content_hash);
        });
        let new_content_hash = canonical::content_hash_hex(&new_rec);
        let new_chain_hash = canonical::chain_hash_hex(None, &new_rec).expect("chain hash");

        let updated: Vec<(String, Vec<u8>)> = listed
            .iter()
            .map(|(name, data)| {
                if name == &summary_record_path {
                    (name.clone(), new_rec.clone())
                } else if name == &summary_manifest_path {
                    (
                        name.clone(),
                        edit_json(data, |um| {
                            um["content_hash"] = serde_json::json!(new_content_hash);
                            um["chain_hash"] = serde_json::json!(new_chain_hash);
                        }),
                    )
                } else if name == ARCHIVE_MANIFEST_PATH {
                    (
                        name.clone(),
                        edit_json(data, |m| {
                            for u in m["units"].as_array_mut().expect("units") {
                                if u["path"].as_str() == Some(summary_unit.path.as_str()) {
                                    u["content_hash"] = serde_json::json!(new_content_hash);
                                    u["chain_hash"] = serde_json::json!(new_chain_hash);
                                }
                            }
                        }),
                    )
                } else {
                    (name.clone(), data.clone())
                }
            })
            .collect();
        repack(&updated)
    };

    // 1. Summary links a daily report listed as lawfully disposed -> DocumentLineage.
    let linked_disposed = rewrite_summary_link(disposed_id, 1, "a".repeat(64));
    let report = export_verify::verify_archive(&linked_disposed);
    assert!(!report.verified());
    assert_eq!(report.content_status(), ArchiveContentStatus::Failed);
    let summary_report = report
        .units
        .iter()
        .find(|u| u.path == summary_unit.path)
        .expect("summary report");
    assert!(
        summary_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentLineage { detail, .. } if detail.contains("lawfully disposed"))),
        "{summary_report:#?}"
    );

    // 2. Summary links a daily report not carried in the packet -> DocumentReference.
    let linked_missing = rewrite_summary_link(99_999, 1, "b".repeat(64));
    let report = export_verify::verify_archive(&linked_missing);
    assert!(!report.verified());
    let summary_report = report
        .units
        .iter()
        .find(|u| u.path == summary_unit.path)
        .expect("summary report");
    assert!(
        summary_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentReference { detail, .. } if detail.contains("does not carry"))),
        "{summary_report:#?}"
    );

    // 3. Summary links a carried daily report with the wrong content_hash -> DocumentLineage.
    let carried_daily = &manifest.units[0];
    let linked_wrong_hash = rewrite_summary_link(
        carried_daily.record_id,
        carried_daily.version_number,
        "c".repeat(64),
    );
    let report = export_verify::verify_archive(&linked_wrong_hash);
    assert!(!report.verified());
    let summary_report = report
        .units
        .iter()
        .find(|u| u.path == summary_unit.path)
        .expect("summary report");
    assert!(
        summary_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentLineage { detail, .. } if detail.contains("disagrees with carried hash"))),
        "{summary_report:#?}"
    );

    // 4. Summary links itself (a weekly_summary target rather than a daily_report) -> DocumentLineage.
    let linked_summary = rewrite_summary_link(
        summary_unit.record_id,
        summary_unit.version_number,
        summary_unit.content_hash.clone(),
    );
    let report = export_verify::verify_archive(&linked_summary);
    assert!(!report.verified());
    let summary_report = report
        .units
        .iter()
        .find(|u| u.path == summary_unit.path)
        .expect("summary report");
    assert!(
        summary_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentLineage { detail, .. } if detail.contains("rather than a daily_report"))),
        "{summary_report:#?}"
    );

    // 5. Summary carries duplicate daily_reports entries -> DocumentLineage.
    let orig_rec = listed
        .iter()
        .find(|(n, _)| n == &summary_record_path)
        .expect("rec")
        .1
        .clone();
    let dup_rec = edit_json(&orig_rec, |env| {
        let first = env["daily_reports"][0].clone();
        env["daily_reports"]
            .as_array_mut()
            .expect("arr")
            .push(first);
    });
    let dup_ch = canonical::content_hash_hex(&dup_rec);
    let dup_chain = canonical::chain_hash_hex(None, &dup_rec).expect("chain");
    let dup_packet = repack(
        &listed
            .iter()
            .map(|(name, data)| {
                if name == &summary_record_path {
                    (name.clone(), dup_rec.clone())
                } else if name == &summary_manifest_path {
                    (
                        name.clone(),
                        edit_json(data, |um| {
                            um["content_hash"] = serde_json::json!(dup_ch);
                            um["chain_hash"] = serde_json::json!(dup_chain);
                        }),
                    )
                } else if name == ARCHIVE_MANIFEST_PATH {
                    (
                        name.clone(),
                        edit_json(data, |m| {
                            for u in m["units"].as_array_mut().expect("units") {
                                if u["path"].as_str() == Some(summary_unit.path.as_str()) {
                                    u["content_hash"] = serde_json::json!(dup_ch);
                                    u["chain_hash"] = serde_json::json!(dup_chain);
                                }
                            }
                        }),
                    )
                } else {
                    (name.clone(), data.clone())
                }
            })
            .collect::<Vec<_>>(),
    );
    let report = export_verify::verify_archive(&dup_packet);
    assert!(!report.verified());
    let summary_report = report
        .units
        .iter()
        .find(|u| u.path == summary_unit.path)
        .expect("summary report");
    assert!(
        summary_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentLineage { detail, .. } if detail.contains("out of order or duplicated"))),
        "{summary_report:#?}"
    );

    // 6. A daily_report carrying non-empty daily_reports links -> DocumentLineage.
    let daily_unit = &manifest.units[0];
    let daily_record_path = format!("{}/record.json", daily_unit.path);
    let daily_manifest_path = format!("{}/manifest.json", daily_unit.path);
    let orig_daily = listed
        .iter()
        .find(|(n, _)| n == &daily_record_path)
        .expect("daily rec")
        .1
        .clone();
    let bad_daily = edit_json(&orig_daily, |env| {
        env["daily_reports"] = serde_json::json!([{
            "record_id": daily_unit.record_id,
            "version_number": daily_unit.version_number,
            "content_hash": daily_unit.content_hash,
        }]);
    });
    let bd_ch = canonical::content_hash_hex(&bad_daily);
    let bd_chain = canonical::chain_hash_hex(None, &bad_daily).expect("chain");
    // Re-chain v2 (if present) isn't needed to observe the source-type finding on v1.
    let bad_daily_packet = repack(
        &listed
            .iter()
            .map(|(name, data)| {
                if name == &daily_record_path {
                    (name.clone(), bad_daily.clone())
                } else if name == &daily_manifest_path {
                    (
                        name.clone(),
                        edit_json(data, |um| {
                            um["content_hash"] = serde_json::json!(bd_ch);
                            um["chain_hash"] = serde_json::json!(bd_chain);
                        }),
                    )
                } else if name == ARCHIVE_MANIFEST_PATH {
                    (
                        name.clone(),
                        edit_json(data, |m| {
                            for u in m["units"].as_array_mut().expect("units") {
                                if u["path"].as_str() == Some(daily_unit.path.as_str()) {
                                    u["content_hash"] = serde_json::json!(bd_ch);
                                    u["chain_hash"] = serde_json::json!(bd_chain);
                                }
                            }
                        }),
                    )
                } else {
                    (name.clone(), data.clone())
                }
            })
            .collect::<Vec<_>>(),
    );
    let report = export_verify::verify_archive(&bad_daily_packet);
    assert!(!report.verified());
    let daily_report = report
        .units
        .iter()
        .find(|u| u.path == daily_unit.path)
        .expect("daily report");
    assert!(
        daily_report
            .findings
            .iter()
            .any(|f| matches!(f, Finding::DocumentLineage { detail, .. } if detail.contains("only weekly_summary records may carry daily_reports"))),
        "{daily_report:#?}"
    );
}
