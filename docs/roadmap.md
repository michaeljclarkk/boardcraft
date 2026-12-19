# Roadmap

Updated 2026-12-19. The Owner sets the scope and completion target for each task.

## Current focus

**Product identity is established.** Boardcraft is the single product name across the Windows executable, server, browser frontend and Android application. Permanent package and executable names, `com.mjc.boardcraft`, Boardcraft environment variables, application storage, database migration metadata, icons, window titles and version `0.1.0` are in place.

The remaining housekeeping work is tracked in the local product-independence checklist. Product feature work resumes when the Owner chooses the next area.

## Product baseline

Boardcraft is a Rust application with one shared UI in `crates/boardcraft-ui` for Windows, the browser and Android. State, validation, commands, loading and recovery belong to the shared UI. Client shells provide bootstrap, OS integration and transport only.

- **Server:** `boardcraft-server` serves the browser frontend, API, files, realtime updates and MCP endpoint.
- **Windows:** `boardcraft.exe` is the native client.
- **Browser:** the shared Rust/WASM UI is served by `boardcraft-server` under `/web/`.
- **Android:** `com.mjc.boardcraft` packages the same shared UI in a native shell.

The latest accepted UI scope is complete as recorded in the workflow register. Pal conversations and execution, and account-wide Trash and Archive, remain separate missing services rather than part of that accepted scope. Live Monday API import and sync are excluded; account-export and spreadsheet imports remain product features.

## Next decisions

1. Finish the remaining product-independence phases: code cleanup, architecture review, dependency audit, database foundation, documentation, independent builds, permanent quality standards and release preparation.
2. Choose the next product area after housekeeping. No feature area is queued by default.

## Engineering rules

- Write and run Rust; verify visible behaviour with Computer Use and GPUI Kit tests.
- Keep one shared UI source. Do not add a second view layer or a platform-specific copy of a product screen.
- Keep persisted identifiers compatible. The product version and application identities change only with an explicit migration or release decision.
- Build and verify affected clients from the current working tree. Record any platform that could not be observed.
