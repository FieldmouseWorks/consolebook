//! Disposition-scope and pinned summary-daily dependency checks for
//! trainee packets (ADR 0030 §10; docs/formats/trainee-packet.md; #64).

use std::collections::{BTreeMap, BTreeSet};

use crate::disposition_evidence::PortableDispositionEvidence;
use crate::export_verify::{ArchiveReport, Finding};
use crate::record_envelope::{self, DailyReports};
use crate::record_export::{
    DISPOSITION_EVIDENCE_PATH, DispositionEvidenceRef, RECORD_FILE, UnitEntry,
};
use crate::zip_container::{Archive, read_entry};

/// Verifies enrollment scope and retained/disposed disjointness for a v2
/// trainee packet's embedded disposition evidence.
pub(super) fn check_disposition_scope(
    enrollment_id: i64,
    units: &[UnitEntry],
    evidence_ref: Option<&DispositionEvidenceRef>,
    evidence: Option<&PortableDispositionEvidence>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let Some(evidence) = evidence else {
        return findings;
    };
    let unit_record_ids: BTreeSet<i64> = units.iter().map(|u| u.record_id).collect();
    let ev_path = evidence_ref.map_or(DISPOSITION_EVIDENCE_PATH, |r| r.path.as_str());

    for entry in &evidence.dispositions {
        if unit_record_ids.contains(&entry.evaluation_record_id) {
            findings.push(Finding::DispositionRecordConflict {
                record_id: entry.evaluation_record_id,
            });
        }
        if entry.enrollment_id != enrollment_id {
            findings.push(Finding::DocumentReference {
                path: ev_path.to_owned(),
                detail: format!(
                    "disposed record {} belongs to enrollment {}, outside packet enrollment {enrollment_id}",
                    entry.evaluation_record_id, entry.enrollment_id
                ),
            });
        }
    }
    findings
}

/// Verifies that every retained weekly summary's pinned `daily_reports` links
/// resolve to carried units in this packet with matching `content_hash`, and
/// never point at a lawfully disposed record or an absent version (ADR 0030 §2
/// forbids disposing a daily report while a retained weekly summary still links
/// it).
pub(super) fn check_summary_daily_links(
    archive: &mut Archive<'_>,
    units: &[UnitEntry],
    evidence: Option<&PortableDispositionEvidence>,
    report: &mut ArchiveReport,
) {
    let carried_hashes: BTreeMap<(i64, i64), &str> = units
        .iter()
        .map(|u| ((u.record_id, u.version_number), u.content_hash.as_str()))
        .collect();
    let disposed_ids: BTreeSet<i64> = evidence
        .map(|doc| {
            doc.dispositions
                .iter()
                .map(|entry| entry.evaluation_record_id)
                .collect()
        })
        .unwrap_or_default();

    for (index, entry) in units.iter().enumerate() {
        let Some(bytes) = read_entry(archive, &format!("{}/{RECORD_FILE}", entry.path))
            .ok()
            .flatten()
        else {
            continue;
        };
        let Ok(envelope) = record_envelope::parse(&bytes) else {
            continue;
        };
        let DailyReports::Present(links) = envelope.daily_reports else {
            continue;
        };
        for link in links {
            if disposed_ids.contains(&link.record_id) {
                report.units[index].findings.push(Finding::DocumentLineage {
                    path: entry.path.clone(),
                    detail: format!(
                        "weekly summary links daily record {} version {}, which is listed as lawfully disposed",
                        link.record_id, link.version_number
                    ),
                });
                continue;
            }
            match carried_hashes.get(&(link.record_id, link.version_number)) {
                None => {
                    report.units[index]
                        .findings
                        .push(Finding::DocumentReference {
                            path: entry.path.clone(),
                            detail: format!(
                                "weekly summary links daily record {} version {}, which the packet does not carry",
                                link.record_id, link.version_number
                            ),
                        });
                }
                Some(&carried_hash) if carried_hash != link.content_hash => {
                    report.units[index].findings.push(Finding::DocumentLineage {
                        path: entry.path.clone(),
                        detail: format!(
                            "weekly summary links daily record {} version {} with content_hash {}, which disagrees with carried hash {carried_hash}",
                            link.record_id, link.version_number, link.content_hash
                        ),
                    });
                }
                Some(_) => {}
            }
        }
    }
}
