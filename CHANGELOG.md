# Changelog

Boardcraft uses [Semantic Versioning](https://semver.org/). The first planned
release is 0.1.0. Dated entries correspond to published tags.

## Unreleased

### Added

- The Windows installer offers Complete, Client only and Server only setup.
- A private, single-use browser link lets the first owner create a workspace and
  open its Welcome board. Server operators can issue another link with `setup-link`.
- Windows and Android remember the selected Boardcraft server between launches.
- Android packaging can produce aligned, unsigned release APKs for external signing.

### Changed

- Settings directs users to their workspace administrator for support.
- Server startup and password resets require an explicit database or
  `BOARDCRAFT_DATABASE_URL`. Set it before upgrading if you relied on the test variable.
