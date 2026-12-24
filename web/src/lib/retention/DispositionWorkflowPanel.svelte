<script lang="ts">
    import { onMount } from 'svelte';
    import { ApiError } from '#lib/api/transport.js';
    import {
        classLabels,
        describeBlocker,
        executeDisposition,
        listDispositionCandidates,
        listDispositionRuns,
        previewDisposition,
        retryDispositionRun,
        triggerLabels,
        type CopyDirectoryInventory,
        type DispositionExecutionReport,
        type DispositionPreview,
        type DispositionReasonCode,
        type DispositionRunSummary,
        type ScopeOption
    } from '#lib/api/retention.js';
    import { instant } from '#lib/format.js';

    let candidates: ScopeOption[] = $state([]);
    let runs: DispositionRunSummary[] = $state([]);
    let selectedIds: number[] = $state([]);
    let preview: DispositionPreview | null = $state(null);
    let previewedRecordIds: number[] = $state([]);
    let report: DispositionExecutionReport | null = $state(null);

    let authorityReference = $state('');
    let reasonCode: DispositionReasonCode = $state('scheduled_retention_elapsed');
    let retainVersionHashes = $state(true);
    let acknowledged = $state(false);

    let busy = $state(false);
    let loaded = $state(false);
    let error = $state('');
    let message = $state('');

    function describe(err: unknown) {
        return err instanceof ApiError
            ? [err.message, ...err.problems].join('. ')
            : 'The server could not be reached.';
    }

    function formatCopyDir(label: string, dir: CopyDirectoryInventory): string {
        if (!dir.reachable) {
            return `${label}: unreachable (${dir.error ?? 'inspect failed'})`;
        }
        return `${label}: ${dir.files.length} file(s)`;
    }

    function invalidatePreview() {
        preview = null;
        previewedRecordIds = [];
        acknowledged = false;
    }

    async function reload() {
        const [cand, runList] = await Promise.all([
            listDispositionCandidates(),
            listDispositionRuns()
        ]);
        candidates = cand;
        runs = runList;
        selectedIds = selectedIds.filter((id) => cand.some((c) => c.id === id));
        invalidatePreview();
        loaded = true;
    }

    onMount(() => {
        reload().catch((err) => {
            error = describe(err);
            loaded = true;
        });
    });

    function toggleCandidate(id: number) {
        invalidatePreview();
        if (selectedIds.includes(id)) {
            selectedIds = selectedIds.filter((item) => item !== id);
        } else {
            selectedIds = [...selectedIds, id];
        }
    }

    async function runPreview(event: SubmitEvent) {
        event.preventDefault();
        if (selectedIds.length === 0) return;
        const snapshotIds = [...selectedIds];
        busy = true;
        error = '';
        message = '';
        report = null;
        invalidatePreview();
        try {
            preview = await previewDisposition(snapshotIds);
            previewedRecordIds = snapshotIds;
        } catch (err) {
            invalidatePreview();
            error = describe(err);
        } finally {
            busy = false;
        }
    }

    async function runExecute(event: SubmitEvent) {
        event.preventDefault();
        if (!preview || !preview.eligible || !acknowledged || previewedRecordIds.length === 0) {
            return;
        }
        busy = true;
        error = '';
        message = '';
        try {
            report = await executeDisposition({
                record_ids: [...previewedRecordIds],
                confirmation_digest: preview.confirmation_digest,
                expires_at: preview.expires_at,
                authority_reference: authorityReference,
                reason_code: reasonCode,
                retain_version_hashes: retainVersionHashes
            });
            // Invalidate confirmation immediately before refreshing lists so a
            // refresh error can never leave a spent confirmation active.
            invalidatePreview();
            authorityReference = '';
            try {
                await reload();
            } catch (refreshErr) {
                error = describe(refreshErr);
            }
            message =
                report.state === 'completed'
                    ? `Disposition run #${report.run_id} completed.`
                    : `Disposition run #${report.run_id} committed to SQLite; post-commit cleanup is pending (${report.state}).`;
        } catch (err) {
            // Invalidate confirmation on any stale/conflict refusal OR ambiguous
            // server/transport error (where the DB deletion may already have
            // committed), leaving it active only on pure 422 field-validation errors.
            if (!(err instanceof ApiError && err.status === 422)) {
                invalidatePreview();
                const base = describe(err);
                error =
                    err instanceof ApiError && err.status < 500
                        ? base
                        : `${base} Refresh disposition runs to verify whether this run committed.`;
            } else {
                error = describe(err);
            }
        } finally {
            busy = false;
        }
    }

    async function retryRun(runId: number) {
        busy = true;
        error = '';
        message = '';
        invalidatePreview();
        try {
            report = await retryDispositionRun(runId);
            await reload();
            message =
                report.state === 'completed'
                    ? `Disposition run #${report.run_id} recovery completed.`
                    : `Disposition run #${report.run_id} remains in state ${report.state}.`;
        } catch (err) {
            error = describe(err);
        } finally {
            busy = false;
        }
    }
</script>

<section class="panel" aria-label="Lawful disposition">
    <h2>Lawful disposition</h2>
    <p>
        Disposition destroys finalized record payloads only after exact-scope preview, eligibility
        verification, and explicit confirmation. Minimal disposition tombstones remain for export
        verification and restore non-resurrection.
    </p>

    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if message}<p role="status">{message}</p>{/if}

    {#if !loaded}
        <p>Loading disposition workspace…</p>
    {:else}
        <form onsubmit={runPreview}>
            <h3>1. Select finalized records to preview</h3>
            {#if candidates.length === 0}
                <p class="quiet">No retained finalized records are available for disposition.</p>
            {:else}
                <fieldset class="candidate-list">
                    <legend>Retained finalized records</legend>
                    {#each candidates as candidate}
                        <label class="candidate-item">
                            <input
                                type="checkbox"
                                checked={selectedIds.includes(candidate.id)}
                                onchange={() => toggleCandidate(candidate.id)}
                                disabled={busy}
                            />
                            <span>{candidate.label}</span>
                        </label>
                    {/each}
                </fieldset>
            {/if}
            <button disabled={busy || selectedIds.length === 0}>
                Preview disposition ({selectedIds.length})
            </button>
        </form>

        {#if preview !== null}
            <div class="preview-card" role="region" aria-label="Disposition preview verdict">
                <h3>2. Exact-scope preview</h3>
                <p role="status">
                    <strong>
                        {preview.eligible
                            ? 'Eligible for confirmed disposition'
                            : 'Blocked — disposition cannot execute'}
                    </strong>
                    · Evaluated {instant(preview.evaluated_at)} · Expires {instant(
                        preview.expires_at
                    )}
                </p>
                <p class="small-note">
                    Confirmation digest: <code>{preview.confirmation_digest}</code>
                </p>

                {#each preview.targets as target}
                    <article class="target-item">
                        <h4>
                            Record #{target.record_id} ({classLabels[target.record_class]}) ·
                            {target.eligible ? 'Eligible' : 'Blocked'}
                        </h4>
                        <p class="small-note">
                            {target.versions.length} version(s) · {target.dependencies
                                .acknowledgments} acknowledgment(s) · {target.dependencies
                                .amendments} amendment(s)
                        </p>
                        {#if target.policy !== null}
                            <p class="small-note">
                                Policy v{target.policy.version_number} ({target.policy.authority}) ·
                                {target.policy.action === 'retain'
                                    ? 'Retain'
                                    : `Destroy after ${target.policy.retention_days} day(s) from ${triggerLabels[target.policy.retention_trigger].toLowerCase()}`}
                            </p>
                        {:else}
                            <p class="small-note">Policy: none configured.</p>
                        {/if}
                        {#if target.versions.length > 0}
                            <ul class="version-list">
                                {#each target.versions as ver}
                                    <li>
                                        v{ver.version_number} ({instant(ver.finalized_at)}):
                                        <code>{ver.content_hash}</code>
                                    </li>
                                {/each}
                            </ul>
                        {/if}
                        {#if target.blockers.length > 0}
                            <ul class="blockers">
                                {#each target.blockers as blocker}
                                    <li>{describeBlocker(blocker)}</li>
                                {/each}
                            </ul>
                        {/if}
                    </article>
                {/each}

                {#if preview.controlled_copies.status === 'inspected'}
                    <p class="small-note">
                        Controlled copies:
                        {formatCopyDir('local backups', preview.controlled_copies.local_backups)};
                        {formatCopyDir('local exports', preview.controlled_copies.local_exports)}{preview
                            .controlled_copies.off_server_copy_dir
                            ? `; ${formatCopyDir('off-server copies', preview.controlled_copies.off_server_copy_dir)}`
                            : ''}.
                    </p>
                {:else}
                    <p class="small-note">
                        Controlled copies: backup layout not configured on this server (execution
                        unavailable).
                    </p>
                {/if}
                {#if preview.recovery_obligations.length > 0}
                    <p class="small-note">
                        Recovery obligations:
                        {preview.recovery_obligations
                            .map((item) => item.replaceAll('_', ' '))
                            .join(' · ')}.
                    </p>
                {/if}
                <p class="small-note quiet">
                    Uncontrolled copies outside this server ({preview.uncontrolled_copies
                        .map((c) => c.replaceAll('_', ' '))
                        .join(', ')}) cannot be erased by Consolebook.
                </p>

                <form onsubmit={runExecute} class="confirm-form">
                    <h3>3. Confirm and execute disposition</h3>
                    <label for="disp-authority-ref">Disposition authority reference</label>
                    <input
                        id="disp-authority-ref"
                        type="text"
                        bind:value={authorityReference}
                        required
                        maxlength="200"
                        placeholder="e.g., Schedule 2026-01 §4.2"
                        disabled={busy || !preview.eligible}
                    />

                    <label for="disp-reason-code">Disposition reason code</label>
                    <select
                        id="disp-reason-code"
                        bind:value={reasonCode}
                        disabled={busy || !preview.eligible}
                    >
                        <option value="scheduled_retention_elapsed">
                            Scheduled retention elapsed
                        </option>
                    </select>

                    <label class="candidate-item">
                        <input
                            type="checkbox"
                            bind:checked={retainVersionHashes}
                            disabled={busy || !preview.eligible}
                        />
                        <span>Retain version hashes in tombstone for hash-chain continuity</span>
                    </label>

                    <label class="candidate-item">
                        <input
                            type="checkbox"
                            bind:checked={acknowledged}
                            disabled={busy || !preview.eligible}
                        />
                        <span>
                            I have reviewed the exact scope, confirmation digest, and uncontrolled
                            copy disclosures
                        </span>
                    </label>

                    <button
                        type="submit"
                        class="danger"
                        disabled={busy ||
                            !preview.eligible ||
                            !acknowledged ||
                            authorityReference.trim().length === 0}
                    >
                        Execute confirmed disposition
                    </button>
                </form>
            </div>
        {/if}

        {#if report !== null}
            <div class="report-card" role="status">
                <h3>Run #{report.run_id} outcome: {report.state}</h3>
                <p>
                    Disposed records: {report.disposed_record_ids.join(', ')} · VACUUM:
                    {report.vacuum_completed ? 'done' : 'pending'} · Recovery ledger:
                    {report.local_ledger_updated ? 'updated' : 'pending'}
                </p>
                <p class="small-note quiet">{report.external_copies_note}</p>
            </div>
        {/if}

        <div class="runs-section">
            <h3>Disposition runs ({runs.length})</h3>
            {#if runs.length === 0}
                <p class="quiet">No disposition runs have been recorded.</p>
            {:else}
                {#each runs as run}
                    <article class="target-item">
                        <h4>
                            Run #{run.id} · {run.state} · {run.disposed_record_count} record(s)
                        </h4>
                        <p class="small-note">
                            {run.authority_reference} · Started {instant(run.started_at)}{run.completed_at
                                ? ` · Completed ${instant(run.completed_at)}`
                                : ''}{run.last_error_code ? ` · Error: ${run.last_error_code}` : ''}
                        </p>
                        {#if run.state !== 'completed'}
                            <button
                                type="button"
                                class="secondary"
                                disabled={busy}
                                onclick={() => retryRun(run.id)}
                            >
                                Retry recovery for run #{run.id}
                            </button>
                        {/if}
                    </article>
                {/each}
            {/if}
        </div>
    {/if}
</section>

<style>
    .candidate-list {
        border: 1px solid light-dark(#d8dce3, #303642);
        border-radius: 6px;
        padding: 0.75rem;
        margin: 0.5rem 0 0.75rem;
    }
    .candidate-item {
        display: flex;
        gap: 0.5rem;
        align-items: flex-start;
        margin: 0.35rem 0;
        font-weight: normal;
    }
    .candidate-item input {
        width: auto;
        margin-top: 0.2rem;
    }
    .preview-card,
    .report-card {
        border: 1px solid light-dark(#cbd5e1, #3b4252);
        border-radius: 6px;
        padding: 0.85rem 1rem;
        margin-top: 1rem;
    }
    .target-item {
        border-top: 1px solid light-dark(#d8dce3, #303642);
        margin-top: 0.75rem;
        padding-top: 0.5rem;
        overflow-wrap: anywhere;
    }
    .version-list {
        margin: 0.35rem 0;
        padding-left: 1.25rem;
        font-size: 0.8rem;
        overflow-wrap: anywhere;
    }
    .blockers {
        margin: 0.35rem 0;
        padding-left: 1.25rem;
        color: #b42318;
    }
    .confirm-form {
        margin-top: 1rem;
        border-top: 1px solid light-dark(#d8dce3, #303642);
        padding-top: 0.75rem;
    }
    .runs-section {
        margin-top: 1.25rem;
    }
    .small-note {
        font-size: 0.85rem;
        overflow-wrap: anywhere;
    }
    .quiet {
        color: #556170;
    }
    button.danger {
        background: #b42318;
        border-color: #b42318;
        color: #fff;
    }
</style>
