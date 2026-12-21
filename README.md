# Boardcraft

[![Scanned by SonarQube Cloud](https://img.shields.io/badge/Scanned_by-SonarQube_Cloud-126ED3?logo=sonarqubecloud&logoColor=white)](https://sonarcloud.io/dashboard?id=michaeljclarkk_boardcraft)

Boardcraft is a shared workspace for teams to plan work, assign tasks and follow progress.
Each row on a board is an item with its own updates, files and history. Change its status
in the table and the same item appears in its new column in Kanban.

![Welcome to Boardcraft on Windows showing grouped items, owners, status, due dates and progress](docs/images/main-table.jpg)

## Try the Welcome board

Open **Welcome to Boardcraft** in the workspace you named during setup.
Find **Choose a launch date** in **Plan your first project**. Switch to **Kanban**
and look for the same item under **Stuck**. Open its speech bubble to ask a teammate
what’s blocking the launch.

![The seven Welcome items grouped by status in Kanban, with Choose a launch date under Stuck](docs/images/kanban.jpg)

- Collect requests with **Form**, or import a spreadsheet or account export.
- Add people, dates, numbers and formulas. Save filters, sorting and grouping for the team.
- Plan dates in **Calendar**, **Timeline** or **Gantt**. Plot locations on **Map**
  or drill into **Charts** to see the items behind a total.
- Mention teammates, reply to updates and preview attachments. Use **Automate** to
  set up rules and check their runs.

## Get started

Already have a server? Open its address in a browser or enter it in the native client.
With the Windows MSI, follow [Windows setup](docs/deployment.md#windows-installer).

To run from source, [build and run Boardcraft on Windows](docs/development.md).
Open the private link in the server terminal to create your owner account and workspace.
Return to [the local development workspace](http://127.0.0.1:5086/) with your email and password.

With Windows open and signed in, use the [desktop CLI](docs/cli.md)
to manage items, updates, files and views, inspect the schema and run GraphQL queries or mutations from PowerShell.

## Supported platforms

| Client | Status | How to connect |
|---|---|---|
| Windows x64 | Supported | Launch `boardcraft.exe` and choose your server. |
| Browser (Chrome) | Supported | Open the server root. It serves the WebAssembly app under `/web/`. A narrow window keeps the desktop controls. |
| Android 10+ (API 29+, arm64 and x86_64) | Supported | [Install the APK](docs/development.md#android) and choose the server on the sign-in screen. |
| iOS | Planned | No native build yet. |
| macOS | Planned | No native build yet. |

The three supported clients share one Rust UI built with [GPUI Kit](https://github.com/longbridge/gpui-kit).
The Rust server handles access, files and live updates. PostgreSQL stores the workspace.

## Documentation

- **Private Rust plugins** · [Installation and permissions](docs/plugins.md) · [SDK and examples](docs/plugin-sdk.md) · [Plugin development skill](plugin-skill/SKILL.md)
- **Run** · [Development](docs/development.md) · [Configuration](docs/configuration.md) · [Desktop CLI](docs/cli.md) · [Troubleshooting](docs/troubleshooting.md)
- **Operate** · [Deployment](docs/deployment.md) · [Database and recovery](docs/database.md) · [Security](SECURITY.md)
- **Contribute** · [Contributing](CONTRIBUTING.md) · [Architecture](docs/architecture.md) · [Dependencies](docs/dependencies.md) · [Testing](docs/testing.md)
- **Follow the project** · [Known issues](docs/troubleshooting.md#known-issues) · [Changelog](CHANGELOG.md) · [Roadmap](docs/roadmap.md) · [Release checklist](docs/testing.md#release-verification-checklist)

## Support Boardcraft

If Boardcraft helps your team, you can [buy me a coffee](https://buymeacoffee.com/michaeljclarkk).

## Licence

Choose [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) for Boardcraft.
Third-party code and assets retain their own terms. See [NOTICE](NOTICE) and
[asset credits](ATTRIBUTION.md).
