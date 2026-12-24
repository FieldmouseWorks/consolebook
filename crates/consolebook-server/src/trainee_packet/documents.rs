//! Typed packet documents and their table-mirroring shape checks
//! (ADR 0015; docs/formats/trainee-packet.md).
//!
//! Every `kind` below is the closed set its table's migration constrains,
//! reused from the module that owns it: a reader parses the vocabulary,
//! never a string, and a value outside the set is a finding, not a row.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::acknowledgments::AckKind;
use crate::lifecycle::{EnrollmentEventKind, PhaseEventKind};
use crate::record_envelope::nullable;
use crate::task_signoffs::SignoffKind;

/// A program version an enrollment event names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionRef {
    pub version_number: i64,
    pub label: String,
}

/// A person as a document names them: the stable identity beside the
/// name shown (`docs/records-integrity.md`: stable ids preserve
/// identity, snapshots preserve what the record said). The name is the
/// stored snapshot where the act stored one — acknowledgments,
/// amendments, signoffs — and the export-time name for enrollment and
/// phase events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub id: i64,
    pub display_name: String,
}

impl Actor {
    /// Every stored name snapshot and every user's name is constrained
    /// non-empty, so an empty name cannot have come from the tables.
    #[must_use]
    pub fn is_named(&self) -> bool {
        !self.display_name.is_empty()
    }
}

/// One enrollment lifecycle event, presented as of export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentEventDoc {
    /// The installation's row identity: recorded order is ascending
    /// `event_id`.
    pub event_id: i64,
    pub kind: EnrollmentEventKind,
    pub occurred_at: i64,
    #[serde(deserialize_with = "nullable")]
    pub actor: Option<Actor>,
    pub reason: String,
    #[serde(deserialize_with = "nullable")]
    pub from_version: Option<VersionRef>,
    #[serde(deserialize_with = "nullable")]
    pub to_version: Option<VersionRef>,
}

impl EnrollmentEventDoc {
    /// The shape the format mandates beyond member types, mirroring
    /// `enrollment_event`'s constraints: a version change names the
    /// version left and a different version reached and gives a reason;
    /// no other kind names a version; a named actor has a name.
    #[must_use]
    pub fn shape_error(&self) -> Option<String> {
        let (id, kind) = (self.event_id, self.kind.as_str());
        if self.actor.as_ref().is_some_and(|actor| !actor.is_named()) {
            return Some(format!("event {id} names its actor with an empty name"));
        }
        match (self.kind, &self.from_version, &self.to_version) {
            (EnrollmentEventKind::VersionChange, Some(from), Some(to)) => {
                if from.version_number < 1 || to.version_number < 1 {
                    Some(format!(
                        "event {id} ({kind}) names a program version below 1"
                    ))
                } else if from.version_number == to.version_number {
                    Some(format!("event {id} ({kind}) reaches the version it left"))
                } else if self.reason.is_empty() {
                    Some(format!("event {id} ({kind}) gives no reason"))
                } else {
                    None
                }
            }
            (EnrollmentEventKind::VersionChange, _, _) => {
                Some(format!("event {id} ({kind}) lacks its version references"))
            }
            (_, None, None) => None,
            _ => Some(format!("event {id} ({kind}) carries version references")),
        }
    }
}

/// One phase history event, presented as of export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhaseEventDoc {
    /// The installation's row identity: effective order is ascending
    /// (`effective_at`, `event_id`).
    pub event_id: i64,
    pub kind: PhaseEventKind,
    /// The pinned version whose phase the event names.
    pub program_version: VersionRef,
    /// The `event_id` of the version change that opened the pin epoch
    /// the event was recorded under; `null` under the original pin.
    #[serde(deserialize_with = "nullable")]
    pub version_change_event_id: Option<i64>,
    pub effective_at: i64,
    pub recorded_at: i64,
    #[serde(deserialize_with = "nullable")]
    pub actor: Option<Actor>,
    pub reason: String,
    #[serde(deserialize_with = "nullable")]
    pub from_phase: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub to_phase: Option<String>,
}

impl PhaseEventDoc {
    /// The shape the format mandates beyond member types, mirroring
    /// `phase_event`'s constraints: an advance names its target, a
    /// return or restart names both phases, and a pause, resume, or
    /// completion names only the phase it happened in; nothing is
    /// effective after it was recorded; a named actor has a name.
    #[must_use]
    pub fn shape_error(&self) -> Option<String> {
        let (id, kind) = (self.event_id, self.kind.as_str());
        if self.actor.as_ref().is_some_and(|actor| !actor.is_named()) {
            return Some(format!(
                "phase event {id} names its actor with an empty name"
            ));
        }
        if self.program_version.version_number < 1 {
            return Some(format!("phase event {id} names a program version below 1"));
        }
        if [&self.from_phase, &self.to_phase]
            .iter()
            .any(|phase| phase.as_deref() == Some(""))
        {
            return Some(format!("phase event {id} names an empty phase"));
        }
        let (from, to) = (self.from_phase.is_some(), self.to_phase.is_some());
        let shaped = match self.kind {
            PhaseEventKind::Advance => to,
            PhaseEventKind::Return | PhaseEventKind::Restart => from && to,
            PhaseEventKind::Pause | PhaseEventKind::Resume | PhaseEventKind::Complete => {
                from && !to
            }
        };
        if !shaped {
            return Some(format!("phase event {id} ({kind}) names the wrong phases"));
        }
        if self.effective_at > self.recorded_at {
            return Some(format!(
                "phase event {id} is effective after it was recorded"
            ));
        }
        None
    }
}

/// `packet/enrollment.json`: the enrollment's own history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentDocument {
    pub enrollment_id: i64,
    pub enrolled_at: i64,
    pub events: Vec<EnrollmentEventDoc>,
    pub phase_events: Vec<PhaseEventDoc>,
}

/// One acknowledgment, from its stored snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcknowledgmentDoc {
    pub record_id: i64,
    pub version_number: i64,
    pub kind: AckKind,
    pub response: String,
    /// The person bound to the version: always the packet's trainee.
    pub user: Actor,
    /// Who spoke: the trainee for their own kinds, never the trainee
    /// for the attested ones.
    pub recorded_by: Actor,
    pub recorded_at: i64,
}

impl AcknowledgmentDoc {
    /// The shape the format mandates beyond member types, mirroring
    /// `acknowledgment`'s constraints: both people have names; a plain
    /// acknowledgment carries no response and every other kind explains
    /// itself; the trainee's own kinds are recorded by the trainee and
    /// the attested kinds never are.
    #[must_use]
    pub fn shape_error(&self) -> Option<String> {
        let what = format!(
            "the {} acknowledgment of record {} version {}",
            self.kind.as_str(),
            self.record_id,
            self.version_number
        );
        if !self.user.is_named() {
            return Some(format!("{what} names its trainee with an empty name"));
        }
        if !self.recorded_by.is_named() {
            return Some(format!("{what} names its recorder with an empty name"));
        }
        let plain = self.kind == AckKind::Acknowledged;
        if plain && !self.response.is_empty() {
            return Some(format!("{what} carries a response"));
        }
        if !plain && self.response.trim().is_empty() {
            return Some(format!("{what} gives no response"));
        }
        let self_recorded = self.recorded_by.id == self.user.id;
        if self.kind.spoken_by_trainee() && !self_recorded {
            return Some(format!(
                "{what} is recorded by someone other than the trainee"
            ));
        }
        if !self.kind.spoken_by_trainee() && self_recorded {
            return Some(format!(
                "{what} is recorded by the trainee it attests about"
            ));
        }
        None
    }
}

/// One amendment: the version it corrected and, once sealed, the
/// successor it produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmendmentDoc {
    pub record_id: i64,
    pub predecessor_version_number: i64,
    #[serde(deserialize_with = "nullable")]
    pub successor_version_number: Option<i64>,
    pub reason: String,
    pub opened_by: Actor,
    pub opened_at: i64,
}

impl AmendmentDoc {
    /// The shape the format mandates beyond member types, mirroring
    /// `amendment`'s constraints: an amendment explains itself and its
    /// authority has a name.
    #[must_use]
    pub fn shape_error(&self) -> Option<String> {
        let what = format!(
            "the amendment of record {} version {}",
            self.record_id, self.predecessor_version_number
        );
        if self.reason.trim().is_empty() {
            return Some(format!("{what} gives no reason"));
        }
        if !self.opened_by.is_named() {
            return Some(format!("{what} names its authority with an empty name"));
        }
        None
    }
}

/// One task signoff row, with the task text it signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignoffDoc {
    /// The installation's row identity: recorded order is ascending
    /// `signoff_id`.
    pub signoff_id: i64,
    pub task_id: i64,
    /// The pinned program version whose task was signed: a history that
    /// spans a version change keeps each signoff's configuration
    /// provenance without the installation.
    pub program_version: VersionRef,
    pub competency_category: String,
    pub competency_name: String,
    pub prompt: String,
    pub kind: SignoffKind,
    pub reason: String,
    pub signed_by: Actor,
    pub signed_at: i64,
}

impl SignoffDoc {
    /// Whether two rows describe their task alike: the pinned version,
    /// competency, and prompt are configuration the version fixes, so
    /// every row for one task carries the same description.
    #[must_use]
    pub fn describes_task_like(&self, other: &Self) -> bool {
        self.task_id == other.task_id
            && self.program_version == other.program_version
            && self.competency_category == other.competency_category
            && self.competency_name == other.competency_name
            && self.prompt == other.prompt
    }
}

/// The shape the format mandates of the signoff history beyond member
/// types, mirroring `task_signoff`'s constraints and triggers and the
/// configuration tables it joins: every signer has a name, every task
/// prompt and competency name is non-empty, every program version is
/// at least 1, every row for one task describes it alike; in recorded
/// order, any signoff after the first for a task supersedes it and
/// records its reason, and a revocation has something to revoke.
#[must_use]
pub fn signoff_shape_errors(signoffs: &[SignoffDoc]) -> Vec<String> {
    let mut first_for_task: BTreeMap<i64, &SignoffDoc> = BTreeMap::new();
    signoffs
        .iter()
        .filter_map(|signoff| {
            let id = signoff.signoff_id;
            let earlier = first_for_task.get(&signoff.task_id).copied();
            if earlier.is_none() {
                first_for_task.insert(signoff.task_id, signoff);
            }
            if !signoff.signed_by.is_named() {
                Some(format!("signoff {id} names its signer with an empty name"))
            } else if signoff.prompt.is_empty() {
                Some(format!("signoff {id} carries an empty task prompt"))
            } else if signoff.competency_name.is_empty() {
                Some(format!("signoff {id} carries an empty competency name"))
            } else if signoff.program_version.version_number < 1 {
                Some(format!("signoff {id} names a program version below 1"))
            } else if let Some(earlier) = earlier
                && !signoff.describes_task_like(earlier)
            {
                Some(format!(
                    "signoff {id} describes task {} differently from signoff {}",
                    signoff.task_id, earlier.signoff_id
                ))
            } else if earlier.is_none() && signoff.kind == SignoffKind::Revoked {
                Some(format!(
                    "signoff {id} revokes task {} before any signoff",
                    signoff.task_id
                ))
            } else if earlier.is_some() && signoff.reason.trim().is_empty() {
                Some(format!(
                    "signoff {id} overrides task {} without a reason",
                    signoff.task_id
                ))
            } else {
                None
            }
        })
        .collect()
}
