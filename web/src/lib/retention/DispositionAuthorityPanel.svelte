<script lang="ts">
    import { onMount } from 'svelte';
    import { refreshAll } from '$app/navigation';
    import { ApiError, listUsers, type UserSummary } from '#lib/api.js';
    import {
        dispositionAuthorityHistory,
        setDispositionAuthority,
        type AuthorityEvent
    } from '#lib/api/retention.js';
    import { instant } from '#lib/format.js';

    let users: UserSummary[] = $state([]);
    let events: AuthorityEvent[] = $state([]);
    let userId = $state(0);
    let granted = $state(true);
    let reason = $state('');
    let busy = $state(false);
    let error = $state('');
    let message = $state('');

    async function reload() {
        const [roster, history] = await Promise.all([listUsers(), dispositionAuthorityHistory()]);
        users = roster.users;
        events = history;
    }

    onMount(() => {
        reload().catch(() => {
            error = 'Disposition authority administration could not be loaded.';
        });
    });

    function name(id: number) {
        return users.find((u) => u.id === id)?.display_name ?? `User ${id}`;
    }

    async function save(event: SubmitEvent) {
        event.preventDefault();
        busy = true;
        error = '';
        message = '';
        try {
            await setDispositionAuthority(userId, granted, reason);
            await reload();
            await refreshAll();
            reason = '';
            message = granted ? 'Disposition authority granted.' : 'Disposition authority revoked.';
        } catch (err) {
            error =
                err instanceof ApiError
                    ? [err.message, ...err.problems].join('. ')
                    : 'The server could not be reached.';
        } finally {
            busy = false;
        }
    }
</script>

<section class="panel" aria-label="Disposition execution authority">
    <h2>Disposition execution authority</h2>
    <p>
        Grant or revoke permission to preview and execute confirmed lawful disposition. This grant
        is completely separate from retention policy administration and is never assigned by default.
    </p>
    <form onsubmit={save}>
        <label for="disposition-authority-user">Disposition authority user</label>
        <select id="disposition-authority-user" bind:value={userId} disabled={busy} required>
            <option value={0} disabled>Select a user</option>
            {#each users as user}
                <option value={user.id}>
                    {user.display_name} ({user.username}){user.capabilities.includes(
                        'execute_disposition'
                    )
                        ? ' — disposition authority held'
                        : ''}
                </option>
            {/each}
        </select>

        <label for="disposition-authority-change">Disposition authority change</label>
        <select id="disposition-authority-change" bind:value={granted} disabled={busy}>
            <option value={true}>Grant disposition execution</option>
            <option value={false}>Revoke disposition execution</option>
        </select>

        <label for="disposition-authority-reason">Reason for disposition authority change</label>
        <textarea
            id="disposition-authority-reason"
            bind:value={reason}
            required
            maxlength="1000"
            disabled={busy}
        ></textarea>

        {#if error}<p class="error" role="alert">{error}</p>{/if}
        {#if message}<p role="status">{message}</p>{/if}
        <button disabled={busy || userId === 0}>Save disposition authority change</button>
    </form>
    <details>
        <summary>Disposition authority history ({events.length})</summary>
        {#each events as event}
            <p>
                {instant(event.recorded_at)} · {name(event.actor_user_id)}
                {event.granted ? 'granted' : 'revoked'} disposition authority for
                {name(event.user_id)}. {event.reason}
            </p>
        {/each}
    </details>
</section>
