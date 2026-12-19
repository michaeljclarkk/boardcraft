# boardcraft

boardcraft is a shared workspace for teams to track work on boards. Each item brings together who’s responsible, when it’s due, the latest discussion and the files people need.

- **Organise work** into groups and customise columns for people, dates, status, numbers and formulas.
- **Collect requests** through forms that add items directly to a board.
- **Save views** with filters, sorting and grouping. Drill into a chart to see the items behind a number.
- **Collaborate on an item** by posting updates, mentioning teammates and previewing attachments. Board changes appear live for other users.

Originally built as an internal tool in C# and React, boardcraft is being rebuilt in Rust with PostgreSQL and [GPUI Kit](https://github.com/longbridge/gpui-kit). Windows, the browser and Android share one Rust UI, with layouts and controls tailored to desktop and touch.

<!-- PORT-STATUS:START -->
## Port map

**100% ported** · Average across 16 areas · [View chart](docs/port-status.svg)

<details>
<summary>Progress by area</summary>

| Area | Ported |
|---|---:|
| [Foundation: database and store](areas/foundation.md) | 100% |
| [Accounts and access](areas/accounts.md) | 100% |
| [Teams and users](areas/teams.md) | 100% |
| [Boards, groups and items](areas/boards.md) | 100% |
| [Columns and cells](areas/columns.md) | 100% |
| [Views and charts](areas/views.md) | 100% |
| [Automation engine](areas/automation.md) | 100% |
| [Notifications](areas/notifications.md) | 100% |
| [History and activity](areas/history.md) | 100% |
| [Realtime](areas/realtime.md) | 100% |
| [Durable jobs](areas/jobs.md) | 100% |
| [UI components](areas/ui.md) | 100% |
| [Files and conversations](areas/files.md) | 100% |
| [Import and export](areas/import.md) | 100% |
| [Search](areas/search.md) | 100% |
| [Android](areas/android.md) | 100% |

Each area counts equally. An area reaches 100% when its workflows and UI match the original tool on every applicable platform. See the [workflow register](docs/workflows.md) for verification details and remaining gaps.

</details>
<!-- PORT-STATUS:END -->

## Development requirements

Install Rust with Cargo, rustfmt and Clippy. Windows desktop builds also need Visual Studio’s **Desktop development with C++** workload, the Windows SDK and CMake. Use a development account without production credentials. Run Android only on the dedicated Pixel 10 emulator (`Reference_Test_Pixel_16G`, `emulator-5556`).

## Open a board in the browser

On Windows, follow the [development guide](docs/development.md#persistent-application-development-loop) to set up the database and web toolchain. With `RUSTDAY_DATABASE_URL` set, run these commands from the checkout root.

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-mobile-edit-host
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
Push-Location crates/web
trunk build
Pop-Location
cargo run --locked -p boardcraft-mobile-edit-host -- serve --database $env:RUSTDAY_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

Open [boardcraft](http://127.0.0.1:5085/) and sign in with the development account configured in `.env`. Windows and Android can connect to the same server and open the same board.

## Project guide

- [Development setup and client commands](docs/development.md)
- [Architecture](docs/architecture.md) and [deployment plan](docs/deployment.md)
- [Roadmap](docs/roadmap.md#next-task) and [known gaps](docs/gaps.md)
- [Contribution rules](AGENTS.md) and [documentation guide](docs/README.md)

## License and credits

boardcraft is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. Copyright (c) 2026 Michael Clark and the boardcraft contributors. Required notices are
in [NOTICE](NOTICE).

Bundled fonts, icons, images and other assets keep their own open licenses; each one is listed
with its author, source and license in [ATTRIBUTION.md](ATTRIBUTION.md).
