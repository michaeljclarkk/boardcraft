# Contributing to Boardcraft

1. [Run the app](docs/development.md) and reproduce the behaviour on a sample board.
2. Find the [owning crate](docs/architecture.md). Keep a change focused on one workflow.
   Include every client that offers it and cover failed saves and retries.
3. Run [focused tests and live checks](docs/testing.md). Include the commands, observed
   result and any untested clients in your change description.
4. Update the relevant guide in place. Add user-visible changes to the
   [unreleased notes](CHANGELOG.md#unreleased). Use sample data for screenshots.
5. Commit with a short summary such as `fix: keep the item draft after a failed save`.
   Explain why the change is needed and how another contributor can check it.

Keep local settings, signing keys and build output private. Review the
[dependency policy](docs/dependencies.md) before changing a pin or lockfile.
[Report security issues privately](SECURITY.md).
