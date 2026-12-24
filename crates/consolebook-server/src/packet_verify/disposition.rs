//! Disposition-scope and pinned summary-daily dependency checks for
//! format-version-2 trainee packets (ADR 0030 §10; docs/formats/trainee-packet.md; #64).

use std::collections::{BTreeMap, BTreeSet};

use crate::disposition_evidence::PortableDispositionEvidence;
use crate::export_verify::{ArchiveReport, Finding};
use crate::programs::RecordType;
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

/// Verifies typed summary-daily dependency integrity for every unit in a v2
/// trainee packet (ADR 0013; ADR 0030 §3, §10):
/// - only `weekly_summary` envelopes may carry non-empty `daily_reports`;
/// - `daily_reports` links are strictly ascending by `(record_id, version_number)`
///   with no duplicates;
/// - every linked target resolves to a carried `daily_report` unit with matching
///   `content_hash`, never a missing version, non-daily record, or disposed record.
pub(super) fn check_summary_daily_links(
    archive: &mut Archive<'_>,
    units: &[UnitEntry],
    evidence: Option<&PortableDispositionEvidence>,
    report: &mut ArchiveReport,
) {
    let mut parsed_units: Vec<Option<record_envelope::Envelope>> = Vec::with_capacity(units.len());
    let mut carried: BTreeMap<(i64, i64), (RecordType, &str)> = BTreeMap::new();
    for entry in units {
        let envelope = read_entry(archive, &format!("{}/{RECORD_FILE}", entry.path))
            .ok()
            .flatten()
            .and_then(|bytes| record_envelope::parse(&bytes).ok());
        if let Some(env) = &envelope {
            carried.insert(
                (entry.record_id, entry.version_number),
                (env.form.record_type, entry.content_hash.as_str()),
            );
        }
        parsed_units.push(envelope);
    }

    let disposed_ids: BTreeSet<i64> = evidence
        .map(|doc| {
            doc.dispositions
                .iter()
                .map(|entry| entry.evaluation_record_id)
                .collect()
        })
        .unwrap_or_default();

    for (index, (entry, envelope)) in units.iter().zip(parsed_units.iter()).enumerate() {
        let Some(envelope) = envelope else {
            continue;
        };
        check_unit_daily_links(
            &entry.path,
            envelope,
            &carried,
            &disposed_ids,
            &mut report.units[index].findings,
        );
    }
}

fn check_unit_daily_links(
    unit_path: &str,
    envelope: &record_envelope::Envelope,
    carried: &BTreeMap<(i64, i64), (RecordType, &str)>,
    disposed_ids: &BTreeSet<i64>,
    findings: &mut Vec<Finding>,
) {
    let DailyReports::Present(links) = &envelope.daily_reports else {
        return;
    };
    if links.is_empty() {
        return;
    }
    if envelope.form.record_type != RecordType::WeeklySummary {
        findings.push(Finding::DocumentLineage {
            path: unit_path.to_owned(),
            detail: format!(
                "only weekly_summary records may carry daily_reports links, not {}",
                envelope.form.record_type.as_str()
            ),
        });
        return;
    }
    if let Some(bad_idx) = links.windows(2).position(|pair| {
        (pair[0].record_id, pair[0].version_number) >= (pair[1].record_id, pair[1].version_number)
    }) {
        findings.push(Finding::DocumentLineage {
            path: unit_path.to_owned(),
            detail: format!(
                "weekly summary daily_reports entry {} is out of order or duplicated (must be strictly ascending by record_id, version_number)",
                bad_idx + 1
            ),
        });
    }
    for link in links {
        if disposed_ids.contains(&link.record_id) {
            findings.push(Finding::DocumentLineage {
                path: unit_path.to_owned(),
                detail: format!(
                    "weekly summary links daily record {} version {}, which is listed as lawfully disposed",
                    link.record_id, link.version_number
                ),
            });
            continue;
        }
        match carried.get(&(link.record_id, link.version_number)) {
            None => {
                findings.push(Finding::DocumentReference {
                    path: unit_path.to_owned(),
                    detail: format!(
                        "weekly summary links daily record {} version {}, which the packet does not carry",
                        link.record_id, link.version_number
                    ),
                });
            }
            Some((target_type, _)) if *target_type != RecordType::DailyReport => {
                findings.push(Finding::DocumentLineage {
                    path: unit_path.to_owned(),
                    detail: format!(
                        "weekly summary links record {} version {}, which is a {} rather than a daily_report",
                        link.record_id,
                        link.version_number,
                        target_type.as_str()
                    ),
                });
            }
            Some((_, carried_hash)) if *carried_hash != link.content_hash => {
                findings.push(Finding::DocumentLineage {
                    path: unit_path.to_owned(),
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
