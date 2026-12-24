# Retention administration

Consolebook supports versioned retention policy configuration, attributed
record holds, and confirmed lawful disposition (ADR 0020; ADR 0030). Saving a
policy, releasing a hold, or checking holds never deletes records on its own;
lawful disposition requires a separate `execute_disposition` grant, an
exact-scope preview, and explicit operator confirmation.

## Assign an operator

A user with `manage_users` opens **Retention → Retention authority** to grant
or revoke policy and hold administration (`manage_retention`), and **Retention
→ Disposition execution authority** to grant or revoke disposition execution
(`execute_disposition`). Neither grant is assigned automatically to any role,
and holding one does not grant the other. Every change records an immutable
attribution trail.

## Preview, confirm, and recover disposition

An operator holding `execute_disposition` selects retained finalized records
under **Retention → Lawful disposition**, runs an exact-scope preview, inspects
eligibility verdicts, blockers, version hashes, policy versions, controlled
copy inventory, uncontrolled-copy disclosures, and recovery obligations, and
explicitly confirms before executing. If post-commit cleanup (`VACUUM`,
recovery ledger sync, clean snapshot, or controlled copy cleanup) fails, the
run remains incomplete and can be retried idempotently from the runs list.

## Record the approved schedule

A retention administrator selects the record class, enters the agency's
approved authority reference, chooses the trigger and action, and records
why the version is being adopted. Consolebook supplies no default schedule.

- Evaluation policies support finalization or enrollment closure as triggers.
- Disposition-event policies use disposition time, independently of evaluation
  policy. Their execution and event expiry arrive with the disposition work.
- Periods are elapsed 24-hour days, not calendar-month/year arithmetic.
- **Retain** authorizes no destruction; **Destroy** records schedule intent
  subject to holds, separate disposition execution authority, and exact-scope
  confirmation.

Saving creates an immutable version. Revisions preserve earlier versions. If
someone else changes the current policy while it is being edited, the save
refuses with a conflict. Use **Load current policy**, review its values, and
enter a new reason before submitting again. Loading current values replaces
unsaved policy fields.

## Place, change, and release holds

Choose the entire installation, a named enrollment, or a named record as the
scope. Choose the hold kind, enter its authority reference, and explain the
preservation instruction. Use invented data in development; authority and
reason fields in a real installation should contain only the metadata needed
to administer the hold, not copied record narratives.

Holds never expire automatically. **Replace hold** records a new scope/kind
and reason and releases the previous hold in the same operation; if replacement
fails, the old hold stays active. **Release hold** displays the scope again and
requires a reason and explicit confirmation. Prior holds and releases remain
visible in history with actor ids and timestamps.

**Check a record's holds** lists the active installation, enrollment, and
record holds that apply to it. A result of zero is not a disposition approval:
policy eligibility, related records and copies, authority, and exact-scope
confirmation have not been evaluated by this lookup.

## Architecture and specifications

Finalized records retain their existing immutability guards; only the confirmed
lawful disposition workflow may purge in-scope payloads while preserving
minimal tombstones. [ADR 0030](decisions/0030-lawful-disposition-scope-and-recovery.md)
and the [disposition scope specification](disposition-scope.md) define the
complete destruction scope, dependency refusal rules, backup/restore ledger
contract, crash/retry states, minimal tombstones with independent retention,
and export verification contracts. See also
[ADR 0020](decisions/0020-retention-policy-and-hold-administration.md).
