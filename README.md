# Boardcraft

Boardcraft is a shared workspace for teams to track work on boards. Each item brings together who’s responsible, when it’s due, the latest discussion and the files people need.

- **Organise work** into groups and customise columns for people, dates, status, numbers and formulas.
- **Collect requests** through forms that add items directly to a board.
- **Save views** with filters, sorting and grouping. Drill into a chart to see the items behind a number.
- **Collaborate on an item** by posting updates, mentioning teammates and previewing attachments. Board changes appear live for other users.

Boardcraft is written in Rust with PostgreSQL and [GPUI Kit](https://github.com/longbridge/gpui-kit). Windows, the browser and Android share one Rust UI, with layouts and controls tailored to desktop and touch.

## Applications

| Application | Name | Purpose |
|---|---|---|
| Server | `boardcraft-server` | Serves the browser frontend, API, files, live updates and MCP endpoint. |
| Windows | `boardcraft.exe` | The native Windows client. |
| Browser | Boardcraft | The shared UI loaded from the Boardcraft server at `/web/`. |
| Android | Boardcraft | Package `com.mjc.boardcraft`; the native Android client. |

Every client uses the same application version. The current version is `0.1.0`.

## Development requirements

Install Rust with [rustup](https://rustup.rs/); the pinned toolchain files install Cargo, rustfmt, Clippy and the required targets. The [dependency policy](docs/dependencies.md) explains the stable and browser-nightly pins. Windows desktop builds also need Visual Studio’s **Desktop development with C++** workload, the Windows SDK and CMake. Android builds need the Android SDK, NDK and a dedicated emulator or device; see the [development guide](docs/development.md). Use a development account without production credentials.

## Run Boardcraft on Windows

On Windows, follow the [development guide](docs/development.md#persistent-application-development-loop) to set up the database and web toolchain. With `BOARDCRAFT_DATABASE_URL` set, run these commands from the checkout root.

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-server -p boardcraft-desktop
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
Push-Location crates/web
trunk build
Pop-Location
cargo run --locked -p boardcraft-server -- serve --database $env:BOARDCRAFT_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

Open Boardcraft at [http://127.0.0.1:5085/](http://127.0.0.1:5085/) and sign in with the development account configured in `.env`. The built Windows executable is `target/debug/boardcraft.exe`. Windows and Android can connect to the same `boardcraft-server` and open the same board.

## Project guide

- [Development setup and client commands](docs/development.md)
- [Dependency, fork and Rust toolchain policy](docs/dependencies.md)
- [Architecture](docs/architecture.md) and [deployment plan](docs/deployment.md)
- [Roadmap](docs/roadmap.md) and [known gaps](docs/gaps.md)
- [Contribution rules](AGENTS.md) and [documentation guide](docs/README.md)

## License and credits

Boardcraft is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Copyright (c) 2026 Michael Clark and the Boardcraft contributors. Third-party notices are in [NOTICE](NOTICE).

Bundled fonts, icons, images and other assets keep their own open licenses; each one is listed with its author, source and license in [ATTRIBUTION.md](ATTRIBUTION.md).
