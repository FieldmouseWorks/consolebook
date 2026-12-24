<script lang="ts">
	import {
		ApiError,
		describeExportError,
		downloadExport,
		recordExportPath,
		recordVersionExportPath,
		recordVersionPdfPath,
		verifyVersion,
		verifyVersionAt,
		type FinalizedView,
		type Verification
	} from '#lib/api.js';

	let {
		draftId,
		sealed,
		viewingSuperseded,
		disabled = false
	}: {
		draftId: number;
		sealed: FinalizedView;
		viewingSuperseded: boolean;
		disabled?: boolean;
	} = $props();

	let verification: Verification | null = $state(null);
	let verifyError = $state('');
	let exportBusy = $state(false);
	let exportError = $state('');
	let exported = $state('');

	async function verifyNow() {
		verifyError = '';
		try {
			verification = !viewingSuperseded
				? await verifyVersion(draftId)
				: await verifyVersionAt(draftId, sealed.meta.version_number);
		} catch (err) {
			verifyError = err instanceof ApiError ? err.message : 'the server could not be reached';
		}
	}

	async function downloadArtifact(path: string) {
		exportError = '';
		exported = '';
		exportBusy = true;
		try {
			exported = await downloadExport(path);
		} catch (err) {
			exportError = describeExportError(err);
		} finally {
			exportBusy = false;
		}
	}
</script>

<section class="panel">
	<h2>Integrity and export</h2>
	<p class="quiet small-note">Content hash: <code>{sealed.meta.content_hash}</code></p>
	<p class="quiet small-note">Chain hash: <code>{sealed.meta.chain_hash}</code></p>
	<div class="row route">
		<button type="button" class="secondary" disabled={disabled || exportBusy} onclick={verifyNow}>
			Verify hashes
		</button>
		{#if verification !== null}
			{#if verification.content_hash_ok && verification.chain_hash_ok}
				<span class="quiet-inline" role="status">
					Recomputed from the stored record: both fingerprints match.
				</span>
			{:else}
				<span class="error" role="alert">
					The stored fingerprints do not match the stored record.
				</span>
			{/if}
		{/if}
		{#if verifyError}
			<span class="error" role="alert">{verifyError}</span>
		{/if}
	</div>
	<p class="quiet small-note">
		Verification proves this record reproduces consistently from what is stored; it is not by itself
		proof against a writer with direct database access.
	</p>
	<div class="row route">
		<button
			type="button"
			disabled={disabled || exportBusy}
			onclick={() => downloadArtifact(recordVersionPdfPath(draftId, sealed.meta.version_number))}
		>
			Download PDF
		</button>
		<button
			type="button"
			class="secondary"
			disabled={disabled || exportBusy}
			onclick={() => downloadArtifact(recordVersionExportPath(draftId, sealed.meta.version_number))}
		>
			Export this version
		</button>
		<button
			type="button"
			class="secondary"
			disabled={disabled || exportBusy}
			onclick={() => downloadArtifact(recordExportPath(draftId))}
		>
			Export all versions
		</button>
		{#if exported}
			<span class="quiet-inline" role="status">Downloaded {exported}.</span>
		{/if}
		{#if exportError}
			<span class="error" role="alert">{exportError}</span>
		{/if}
	</div>
	<p class="quiet small-note">
		Download PDF renders a printable Typst presentation from the stored record envelope. An export
		archive carries the stored record bytes verbatim beside a manifest and verifies anywhere with
		<code>consolebook-server export verify</code>.
	</p>
</section>

<style>
	.panel {
		background: #fff;
		border: 1px solid #d8dee5;
		border-radius: 8px;
		padding: 1rem 1.25rem;
		margin-bottom: 1rem;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		gap: 0.65rem;
		align-items: center;
	}
	.route {
		margin-top: 0.75rem;
	}
	.quiet {
		color: #556170;
	}
	.quiet-inline {
		color: #556170;
		font-size: 0.9rem;
	}
	.small-note {
		font-size: 0.85rem;
		margin: 0.35rem 0 0;
		overflow-wrap: anywhere;
	}
	.error {
		color: #b42318;
		font-size: 0.9rem;
	}
	button {
		background: #1b365d;
		color: #fff;
		border: 1px solid #1b365d;
		border-radius: 6px;
		padding: 0.45rem 0.9rem;
		font: inherit;
		cursor: pointer;
	}
	button.secondary {
		background: #fff;
		color: #1b365d;
	}
	button:disabled {
		opacity: 0.6;
		cursor: not-allowed;
	}
</style>
