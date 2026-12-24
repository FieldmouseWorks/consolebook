import { request } from './transport';

export type RecordClass = 'daily_report' | 'weekly_summary' | 'phase_evaluation' | 'disposition_event';
export type RetentionTrigger = 'finalized_at' | 'enrollment_closed_at' | 'disposed_at';
export type RetentionAction = 'retain' | 'destroy';
export type HoldKind = 'litigation' | 'anticipated_litigation' | 'audit' | 'investigation' | 'public_records_request' | 'other';
export type HoldScope = { kind: 'installation' } | { kind: 'enrollment'; enrollment_id: number } | { kind: 'record'; record_id: number };
export interface PolicyInput {
    record_class: RecordClass; expected_current_id: number | null; authority: string;
    retention_trigger: RetentionTrigger; retention_days: number; action: RetentionAction; reason: string;
}
export interface Policy extends Omit<PolicyInput, 'expected_current_id'> {
    id: number; version_number: number; supersedes_id: number | null; created_by: number; created_at: number;
}
export interface HoldInput { scope: HoldScope; kind: HoldKind; authority: string; reason: string }
export interface Hold extends HoldInput {
    id: number; created_by: number; created_at: number; replaces_id: number | null;
    release: { released_by: number; released_at: number; reason: string; replacement_id: number | null } | null;
}
export interface AuthorityEvent { id: number; user_id: number; granted: boolean; actor_user_id: number; reason: string; recorded_at: number }
export interface ScopeOption { id: number; label: string }
export interface ScopeOptions { enrollments: ScopeOption[]; records: ScopeOption[] }
export const listPolicies = () => request<Policy[]>('/api/retention/policies');
export const savePolicy = (input: PolicyInput) => request<{ id: number }>('/api/retention/policies', { method: 'POST', body: JSON.stringify(input) });
export const listHolds = () => request<Hold[]>('/api/retention/holds');
export const listScopes = () => request<ScopeOptions>('/api/retention/scopes');
export const recordHolds = (id: number) => request<Hold[]>(`/api/retention/records/${id}/holds`);
export const saveHold = (input: HoldInput, replaces: number | null) => request<{ id: number }>(replaces === null ? '/api/retention/holds' : `/api/retention/holds/${replaces}/replace`, { method: 'POST', body: JSON.stringify(input) });
export const releaseHold = (id: number, reason: string) => request<void>(`/api/retention/holds/${id}/release`, { method: 'POST', body: JSON.stringify({ reason }) });
export const authorityHistory = () => request<AuthorityEvent[]>('/api/retention/authority');
export const setAuthority = (user_id: number, granted: boolean, reason: string) => request<void>('/api/retention/authority', { method: 'POST', body: JSON.stringify({ user_id, granted, reason }) });
export const dispositionAuthorityHistory = () => request<AuthorityEvent[]>('/api/retention/disposition/authority');
export const setDispositionAuthority = (user_id: number, granted: boolean, reason: string) => request<void>('/api/retention/disposition/authority', { method: 'POST', body: JSON.stringify({ user_id, granted, reason }) });

export type DispositionReasonCode = 'scheduled_retention_elapsed' | 'restore_ledger_reconciliation' | 'metadata_retention_elapsed';
export type DispositionRunState = 'db_committed_vacuum_pending' | 'copy_cleanup_pending' | 'completed';

export interface DispositionBlocker {
    kind: string;
    [key: string]: unknown;
}

export interface DispositionPolicySummary {
    id: number;
    record_class: RecordClass;
    version_number: number;
    authority: string;
    retention_trigger: RetentionTrigger;
    retention_days: number;
    action: RetentionAction;
    trigger_at: number | null;
    eligible_at: number | null;
}

export interface DispositionTargetPreview {
    record_id: number;
    enrollment_id: number;
    record_class: RecordClass;
    versions: { version_number: number; content_hash: string; finalized_at: number }[];
    dependencies: {
        evaluation_versions: number;
        acknowledgments: number;
        amendments: number;
        draft_snapshots: number;
        review_decisions: number;
    };
    policy: DispositionPolicySummary | null;
    active_holds: { id: number; kind: HoldKind; authority: string; reason: string }[];
    referencing_summary_ids: number[];
    blockers: DispositionBlocker[];
    eligible: boolean;
}

export interface CopyDirectoryInventory {
    path: string;
    reachable: boolean;
    files: { name: string; size_bytes: number }[];
    error: string | null;
}

export type ControlledCopyInventory =
    | { status: 'not_configured' }
    | {
          status: 'inspected';
          database_present: boolean;
          wal_present: boolean;
          local_backups: CopyDirectoryInventory;
          local_exports: CopyDirectoryInventory;
          off_server_copy_dir: CopyDirectoryInventory | null;
      };

export interface DispositionPreview {
    evaluated_at: number;
    expires_at: number;
    eligible: boolean;
    targets: DispositionTargetPreview[];
    controlled_copies: ControlledCopyInventory;
    uncontrolled_copies: string[];
    recovery_obligations: string[];
    confirmation_digest: string;
}

export interface DispositionExecutionInput {
    record_ids: number[];
    confirmation_digest: string;
    expires_at: number;
    authority_reference: string;
    reason_code: DispositionReasonCode;
    retain_version_hashes: boolean;
}

export interface DispositionExecutionReport {
    run_id: number;
    state: DispositionRunState;
    disposed_record_ids: number[];
    last_error_code: string | null;
    vacuum_completed: boolean;
    local_ledger_updated: boolean;
    clean_snapshot: string | null;
    removed_local_files: string[];
    removed_copy_files: string[];
    copy_cleanup_detail: string | null;
    external_copies_note: string;
}

export interface DispositionRunSummary {
    id: number;
    actor_user_id: number;
    authority_reference: string;
    reason_code: DispositionReasonCode;
    method: string;
    state: DispositionRunState;
    started_at: number;
    completed_at: number | null;
    last_error_code: string | null;
    disposed_record_count: number;
}

export const listDispositionCandidates = () => request<ScopeOption[]>('/api/retention/disposition/candidates');
export const previewDisposition = (record_ids: number[]) =>
    request<DispositionPreview>('/api/retention/disposition/preview', { method: 'POST', body: JSON.stringify({ record_ids }) });
export const executeDisposition = (input: DispositionExecutionInput) =>
    request<DispositionExecutionReport>('/api/retention/disposition/execute', { method: 'POST', body: JSON.stringify(input) });
export const listDispositionRuns = () => request<DispositionRunSummary[]>('/api/retention/disposition/runs');
export const retryDispositionRun = (id: number) =>
    request<DispositionExecutionReport>(`/api/retention/disposition/runs/${id}/retry`, { method: 'POST' });

export function describeBlocker(blocker: DispositionBlocker): string {
    switch (blocker.kind) {
        case 'unfinalized_record': return 'Record is not finalized';
        case 'open_amendment': return `Open amendment (#${blocker.amendment_id}) must finish first`;
        case 'no_policy': return 'No retention policy configured for this record class';
        case 'retain_policy': return `Policy v${blocker.version_number} (${blocker.authority}) requires retention`;
        case 'enrollment_not_closed': return `Enrollment #${blocker.enrollment_id} is still open`;
        case 'within_retention_period': return `Retention period has not elapsed (${Math.ceil(Number(blocker.remaining_seconds ?? 0) / 86400)} day(s) remaining)`;
        case 'active_hold': return `Active hold #${blocker.hold_id} (${blocker.authority})`;
        case 'dependent_summary_retained': return `Referenced by retained weekly summary ${(blocker.summary_record_ids as number[] | undefined)?.join(', ') ?? ''}`;
        case 'dependent_summary_blocked': return `Dependent weekly summary ${(blocker.summary_record_ids as number[] | undefined)?.join(', ') ?? ''} is blocked`;
        default: return blocker.kind.replaceAll('_', ' ');
    }
}
export const classLabels: Record<RecordClass, string> = { daily_report: 'Daily reports', weekly_summary: 'Weekly summaries', phase_evaluation: 'Phase evaluations', disposition_event: 'Disposition events' };
export const triggerLabels: Record<RetentionTrigger, string> = { finalized_at: 'Finalization', enrollment_closed_at: 'Enrollment closure', disposed_at: 'Disposition' };
export const holdLabels: Record<HoldKind, string> = { litigation: 'Litigation', anticipated_litigation: 'Anticipated litigation', audit: 'Audit', investigation: 'Investigation', public_records_request: 'Public records request', other: 'Other authority' };
export function scopeLabel(scope: HoldScope, options: ScopeOptions): string {
    if (scope.kind === 'installation') return 'Entire installation';
    if (scope.kind === 'enrollment') return options.enrollments.find(e => e.id === scope.enrollment_id)?.label ?? `Enrollment ${scope.enrollment_id}`;
    return options.records.find(r => r.id === scope.record_id)?.label ?? `Record ${scope.record_id}`;
}
