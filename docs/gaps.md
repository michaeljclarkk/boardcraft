# Known gaps

Updated 2026-12-19. This is the current list of behaviour that is missing, deliberately excluded or not verified. A gap leaves this list only when the running application demonstrates the fix.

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
- At the 2026-12-19 identity checkpoint, the complete board database test target had eight stale-expectation failures (migration-count and wide-row JSON assertions) and the shared client library had one label-decoding expectation failure. These are outside the identity change and remain to be addressed under quality housekeeping.

## Deferred infrastructure

The local pgrust database is the selected development engine. Using pgrust for a shared deployment remains deferred until its licence and production-readiness criteria are satisfied; PostgreSQL remains the rollback target. See [deferred.md](deferred.md).
