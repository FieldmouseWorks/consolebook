<script lang="ts">
	import {
		ApiError,
		recordSignoff,
		signoffMatrix,
		type SignoffKind,
		type SignoffTask
	} from '#lib/api.js';
	import { instant } from '#lib/format.js';

	let {
		enrollmentId,
		busy = $bindable(false)
	}: {
		enrollmentId: number;
		busy?: boolean;
	} = $props();

	// Task signoffs: versioned per task; overrides carry a reason.
	let signoffs: SignoffTask[] = $state([]);
	let signoffError = $state('');
	let overrideReason: Record<number, string> = $state({});

	async function reloadSignoffs() {
		try {
			signoffs = (await signoffMatrix(enrollmentId)).tasks;
		} catch {
			signoffs = [];
		}
	}

	$effect(() => {
		void reloadSignoffs();
	});

	async function sign(task: SignoffTask, kind: SignoffKind) {
		signoffError = '';
		busy = true;
		try {
			await recordSignoff(
				enrollmentId,
				task.task_id,
				kind,
				task.history > 0 ? overrideReason[task.task_id] : undefined
			);
			overrideReason[task.task_id] = '';
			await reloadSignoffs();
		} catch (err) {
			signoffError = err instanceof ApiError ? err.message : 'the server could not be reached';
		} finally {
			busy = false;
		}
	}

	function signoffLabel(task: SignoffTask): string {
		switch (task.kind) {
			case 'observed':
				return 'Observed';
			case 'demonstrated':
				return 'Demonstrated';
			case 'revoked':
				return 'Revoked';
			case null:
				return '—';
		}
	}
</script>

<section class="panel">
	<h2>Task signoffs</h2>
	<p class="quiet">
		A signoff records that a configured task was observed or
		demonstrated. Changing recorded state is an override: it takes
		review authority and a reason, and the history stays.
	</p>
	{#if signoffs.length === 0}
		<p class="quiet">The pinned version defines no tasks.</p>
	{:else}
		<table class="grid">
			<thead>
				<tr>
					<th>Task</th>
					<th>State</th>
					<th></th>
				</tr>
			</thead>
			<tbody>
				{#each signoffs as task (task.task_id)}
					<tr>
						<td>
							<strong>{task.competency_name}</strong>
							<p class="quiet signoff-prompt">{task.prompt}</p>
						</td>
						<td>
							{signoffLabel(task)}
							{#if task.signed_by_display_name}
								<p class="quiet signoff-prompt">
									by {task.signed_by_display_name}
									{#if task.signed_at}
										{instant(task.signed_at)}
									{/if}
									{#if task.reason}
										— {task.reason}
									{/if}
								</p>
							{/if}
						</td>
						<td>
							<div class="signoff-controls">
								{#if task.history > 0}
									<input
										aria-label={`Override reason for ${task.prompt}`}
										placeholder="Override reason"
										bind:value={overrideReason[task.task_id]}
									/>
								{/if}
								<div class="signoff-buttons">
									<button
										type="button"
										class="secondary small"
										disabled={busy ||
											(task.history > 0 &&
												!(overrideReason[task.task_id] ?? '').trim())}
										onclick={() => sign(task, 'observed')}
									>
										Observed
									</button>
									<button
										type="button"
										class="secondary small"
										disabled={busy ||
											(task.history > 0 &&
												!(overrideReason[task.task_id] ?? '').trim())}
										onclick={() => sign(task, 'demonstrated')}
									>
										Demonstrated
									</button>
									{#if task.kind !== null && task.kind !== 'revoked'}
										<button
											type="button"
											class="secondary small"
											disabled={busy ||
												!(overrideReason[task.task_id] ?? '').trim()}
											onclick={() => sign(task, 'revoked')}
										>
											Revoke
										</button>
									{/if}
								</div>
							</div>
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
	{/if}
	{#if signoffError}
		<p class="error" role="alert">{signoffError}</p>
	{/if}
</section>

<style>
	.quiet {
		opacity: 0.7;
		margin: 0 0 0.75rem;
	}
	.signoff-prompt {
		margin: 0.15rem 0 0;
		font-size: 0.85rem;
	}
	.signoff-controls {
		display: flex;
		flex-direction: column;
		gap: 0.4rem;
		align-items: flex-start;
	}
	.signoff-controls input {
		width: 100%;
		min-width: 15rem;
		margin: 0;
		padding: 0.35rem 0.55rem;
		font-size: 0.88rem;
	}
	.signoff-buttons {
		display: flex;
		gap: 0.4rem;
		flex-wrap: nowrap;
	}
</style>
