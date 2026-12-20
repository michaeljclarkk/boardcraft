# Contributing to Boardcraft

## Report an issue

Search open and closed issues, pull requests and recent changes on `develop` first.
If someone has reported the same problem, add any new evidence there. Report
[security issues privately](SECURITY.md).

For a bug, give the commit or version, client, OS or browser, account role and
the smallest steps that reproduce it on a sample board. Describe what you
expected, what happened and whether the change survived a reload. Remove private
board data, credentials and connection details from screenshots and logs.

For a feature, describe who needs it, the task they are trying to finish and
how they could tell it worked. Include what should happen if a save fails.

## Pick up an issue

Read the comments and linked pull requests. Leave a comment saying which part
you’re taking. Respect work in progress. If a claim has had no visible progress
for 24 hours, post an update before taking over. For an open pull request, ask
the author first and give them 24 hours to respond. Credit any work you reuse.
If you stop, leave a note about what you found.

## Make the change

1. [Run Boardcraft](docs/development.md) and reproduce the problem. Find the
   [owning crate](docs/architecture.md). Keep shared behaviour in `boardcraft-ui`
   and cover every client that offers the action.
2. Keep one issue per pull request. Separate code moves, dependency updates,
   formatting sweeps and workflow changes from behaviour changes.
3. Preserve regression coverage. For a fix, add a focused test that fails before
   the fix and passes after it. Name it for the action and observable result.
4. Follow the [Rust style and checks](docs/testing.md#rust-checks). Update the
   relevant guide and [unreleased notes](CHANGELOG.md#unreleased) for user-visible
   changes. Review the [dependency policy](docs/dependencies.md) before changing a pin.
5. Keep local settings, signing keys, build output and scratch files private.
   Use a short commit title such as `fix: keep the item draft after a failed save`.

## Open a pull request

Branch from `develop` and target `develop` for normal pull requests. Maintainers
stage changes on `release`. The [publication workflow](docs/testing.md#release-branches-and-versions)
advances protected `main`.

Check for overlapping work again. Link an existing fix if it already covers
the issue. Otherwise, use a short title and describe the change in this order.

- Start with what the user gains. Use `Fixes #123` for a complete fix or
  `Part of #123` with what remains. Link any prerequisite pull requests.
- Describe the symptom, cause, fix and affected clients.
- Name the regression test and the result it protects. List the commands and
  [live checks](docs/testing.md#live-workflows) you ran, where they ran, failures
  and anything you couldn’t verify. Explain any removed or skipped tests.

Keep unfinished work in draft. If a check fails, report what you tried and
link evidence for any failure you also reproduced on `develop`. Aim to respond
to review within three days. Explain how you addressed each concern or why
you kept the existing behaviour.
