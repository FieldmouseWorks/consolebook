//! Read-only operator listing for disposition runs and selectable finalized
//! records (ADR 0030; #290). All responses are content-free and gated strictly
//! on `Capability::ExecuteDisposition`.

use anyhow::{Context, Result};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use super::{RetentionRefusal, ScopeOption, authorized_read};
use crate::capabilities::Capability;
use crate::disposition_evidence::{
    DispositionErrorCode, DispositionMethod, DispositionReasonCode, DispositionRunState,
};

/// Content-free summary of one durable `disposition_run` row for the operator
/// recovery and audit status view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DispositionRunSummary {
    pub id: i64,
    pub actor_user_id: i64,
    pub authority_reference: String,
    pub reason_code: DispositionReasonCode,
    pub method: DispositionMethod,
    pub state: DispositionRunState,
    pub started_at: i64,
    pub completed_at: Option<i64>,
    pub last_error_code: Option<DispositionErrorCode>,
    pub disposed_record_count: i64,
}

/// Lists durable disposition runs newest-first for `execute_disposition` holders.
pub async fn list_disposition_runs(
    pool: &SqlitePool,
    actor: i64,
) -> Result<Result<Vec<DispositionRunSummary>, RetentionRefusal>> {
    let mut tx = match authorized_read(pool, actor, Capability::ExecuteDisposition).await? {
        Ok(tx) => tx,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let rows = sqlx::query(
        "SELECT r.id, r.actor_user_id, r.authority_reference, r.reason_code, r.method,
                r.state, r.started_at, r.completed_at, r.last_error_code,
                COUNT(e.id) AS disposed_record_count
         FROM disposition_run r
         LEFT JOIN disposition_event e ON e.disposition_run_id = r.id
         GROUP BY r.id
         ORDER BY r.id DESC",
    )
    .fetch_all(&mut *tx)
    .await
    .context("reading disposition runs")?;
    tx.commit().await?;

    let mut runs = Vec::with_capacity(rows.len());
    for row in rows {
        let reason_str: String = row.get("reason_code");
        let method_str: String = row.get("method");
        let state_str: String = row.get("state");
        let err_str: Option<String> = row.get("last_error_code");
        runs.push(DispositionRunSummary {
            id: row.get("id"),
            actor_user_id: row.get("actor_user_id"),
            authority_reference: row.get("authority_reference"),
            reason_code: DispositionReasonCode::parse(&reason_str)
                .ok_or_else(|| anyhow::anyhow!("unknown disposition reason_code: {reason_str}"))?,
            method: DispositionMethod::parse(&method_str)
                .ok_or_else(|| anyhow::anyhow!("unknown disposition method: {method_str}"))?,
            state: DispositionRunState::parse(&state_str)
                .ok_or_else(|| anyhow::anyhow!("unknown disposition state: {state_str}"))?,
            started_at: row.get("started_at"),
            completed_at: row.get("completed_at"),
            last_error_code: err_str
                .as_deref()
                .map(|code| {
                    DispositionErrorCode::parse(code).ok_or_else(|| {
                        anyhow::anyhow!("unknown disposition last_error_code: {code}")
                    })
                })
                .transpose()?,
            disposed_record_count: row.get("disposed_record_count"),
        });
    }
    Ok(Ok(runs))
}

/// Lists retained finalized evaluation records selectable for exact-scope
/// disposition preview. Gated on `Capability::ExecuteDisposition` so an
/// executor does not need `manage_retention` to select targets.
pub async fn disposition_candidates(
    pool: &SqlitePool,
    actor: i64,
) -> Result<Result<Vec<ScopeOption>, RetentionRefusal>> {
    let mut tx = match authorized_read(pool, actor, Capability::ExecuteDisposition).await? {
        Ok(tx) => tx,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let rows = sqlx::query(
        "SELECT r.id, u.display_name, f.name, COUNT(v.id) AS version_count
         FROM evaluation_record r
         JOIN enrollment e ON e.id = r.enrollment_id
         JOIN user u ON u.id = e.user_id
         JOIN evaluation_form f ON f.id = r.evaluation_form_id
         JOIN evaluation_version v ON v.evaluation_record_id = r.id
         GROUP BY r.id
         ORDER BY r.id",
    )
    .fetch_all(&mut *tx)
    .await
    .context("reading disposition candidate records")?;
    tx.commit().await?;

    let options = rows
        .into_iter()
        .map(|row| {
            let id: i64 = row.get("id");
            let trainee: String = row.get("display_name");
            let form: String = row.get("name");
            let versions: i64 = row.get("version_count");
            ScopeOption {
                id,
                label: format!("{trainee} — {form} (record {id}, {versions} version(s))"),
            }
        })
        .collect();
    Ok(Ok(options))
}
