# Workflow

[AGENTS.md](../AGENTS.md) holds the project contract; [CONTRIBUTING.md](../CONTRIBUTING.md) owns the required gate sequence and engineering rules; [the roadmap](roadmap.md) tracks product state.

## Authority and scope

- The user's request is the source of authorization; repository rules govern how authorized work is done.
- Merging needs no separate grant: open PRs ready for review (never as drafts) and leave merging to maintainers once CI is green and all review conversations are resolved ([AGENTS.md](../AGENTS.md#pull-requests)). PRs touching an ADR or `PRINCIPLES.md` wait for the owner's merge.
- Deployments and releases require explicit owner authorization.
- Use invented agencies, people, and incidents only; keep real operational data and credentials out of issues, commits, fixtures, and logs. Security reports follow [SECURITY.md](../SECURITY.md) privately.

## Working loop

1. For non-trivial work, use one primary GitHub issue (search first), an issue-linked branch, and one PR.
2. Keep tracked guidance vendor- and model-neutral (`scripts/check-guidance-names.sh` enforces this).
3. Iterate with focused checks from [docs/development.md](development.md), then run the full local gate with `cargo xtask proof` (see [consolebook-proof](../.agents/skills/consolebook-proof/SKILL.md)). There is no documentation-only exemption from required gates.
4. Keep local, hosted PR, and merged-main results distinct, and report only checks you actually ran.
5. New correctness checks should be proven to fail against the broken behavior they guard against.
6. After merge, clean up your worktree and local branch.
