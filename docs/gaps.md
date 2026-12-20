# Known gaps

See [workflow verification](workflows.md) for test coverage and outstanding platform checks.

## Missing services and excluded scope

- **Pal conversations and execution:** Boardcraft keeps Pal settings and workspace chats, but Pal conversations, execution, chat tools and thread responses are not implemented.
- **Account-wide Trash and Archive:** board-level archive and trash recovery exist. Account-wide inventory and restore are not implemented.
- **Monday API import and sync:** excluded. Spreadsheet import, account-export import and export stay supported.
- **LiteDB preview:** deliberately out of scope. Unknown file types still download and show the unavailable-preview explanation.
- **Android below API 29:** not supported. The minimum is API 29 because modern Android downloads use MediaStore.
- **Deployment packaging:** the repository has no Compose file, production container image or CI packaging. The shapes in [deployment.md](deployment.md) are a target, not a running deployment.

## Verification limits

- Running Android depends on the dedicated emulator or device documented in [development.md](development.md). Host tests exercise the encrypted record format but do not prove Android Keystore behaviour at runtime.
- Native pickers and OS dialogs can differ from the shared controls. A shared UI test does not demonstrate a native picker or touch gesture.
- Optional capabilities that depend on the OS, codec, font or external service remain unverified where no live check exercised them. Examples include rare codec and document variants, native signature pickers, rotated chart labels and desktop window-management details.
- The browser is served only by `boardcraft-server`; a test double, static preview server or alternate view layer is not a supported product path.

## Test failures to recheck

Earlier runs reported eight board database failures involving migration counts and wide-row
JSON, plus a client label-decoding failure. Other cases to recheck include the recurring
board-import job fixture (missing `accounts`), loopback status saves rejected with
`LegacySettings`, and shared UI tests. Focused test runs did not establish whether all of
these failures still reproduce.

## Deferred infrastructure

The local pgrust database is the selected development engine. Using pgrust for a shared deployment remains deferred until its licence and production-readiness criteria are satisfied; PostgreSQL remains the rollback target. See [deferred.md](deferred.md).
