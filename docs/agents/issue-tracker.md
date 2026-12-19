# Issue tracker: GitHub

Issues and specs live in GitHub Issues for BerserkerDotNet/CodeShield.
Use the `gh` CLI for tracker operations.

## Target repository

Before the first issue creation in a session, run
`gh repo view --json nameWithOwner` and verify the target is
BerserkerDotNet/CodeShield. Confirm unexpected targets with the user.

## Operations

- Publish a ticket: `gh issue create --title "..." --body-file <path>`.
  Put multiline bodies in a UTF-8 file.
- Fetch a ticket: `gh issue view <number> --json number,title,body,labels,comments`.
- List tickets: `gh issue list --state open --json number,title,labels`;
  add label filters as needed.
- Comment: `gh issue comment <number> --body-file <path>`.
- Apply or remove labels: `gh issue edit <number> --add-label "..."` or
  `gh issue edit <number> --remove-label "..."`.
- Close: post the explanation as a comment, then run `gh issue close <number>`.
  Post comments separately even when an issue is already closed.

## Relationships

Use native GitHub sub-issues and blocking dependencies when available.

- Link a child: `gh issue edit <parent> --add-sub-issue <child>`.
- Add a blocker: `gh issue edit <child> --add-blocked-by <blocker>`.

These CLI relationship flags require gh 2.94 or newer. With older versions,
use the REST API:

- Sub-issue: `gh api --method POST repos/BerserkerDotNet/CodeShield/issues/<parent>/sub_issues -F sub_issue_id=<child-db-id>`.
- Blocker: `gh api --method POST repos/BerserkerDotNet/CodeShield/issues/<child>/dependencies/blocked_by -F issue_id=<blocker-db-id>`.

Obtain numeric database IDs with
`gh api repos/BerserkerDotNet/CodeShield/issues/<number> --jq .id`.

If native relationships are unavailable, put `Part of #<parent>` or
`Blocked by: #<number>` at the top of the child body and add children
to the parent's task list. A ticket is startable only when every blocker
is closed.

## Pull requests as a triage surface

**PRs as a request surface: no.**

## Wayfinding

A map is one issue labelled `wayfinder:map`, with Notes,
Decisions-so-far, and Fog sections. Its tickets are child issues labelled
`wayfinder:<type>`: research, prototype, grilling, or task.

Choose the first open child in map order that has no assignee and no open
blockers. Claim it with `gh issue edit <number> --add-assignee @me`.
Resolve it by commenting with the answer, closing it, and appending a
summary and link to the map's Decisions-so-far section.
