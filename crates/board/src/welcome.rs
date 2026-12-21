//! First-install examples use ordinary board commands so every example remains editable.
use crate::{BoardId, organization, store::*, views::*, workspaces};
use postgres::Transaction;
use uuid::Uuid;

pub fn create(tx: &mut Transaction<'_>, owner: Uuid, name: &str) -> Result<Uuid, String> {
    let workspace = Uuid::new_v4();
    workspaces::create_workspace(tx, workspace, owner, name, None)
        .map_err(|_| "Cannot create workspace")?
        .ok_or("Workspace already exists")?;
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let id = board.as_uuid();
    organization::create_board(tx, id, workspace, "Welcome to Boardcraft", 0, owner)
        .map_err(|_| "Cannot create Welcome board")?;
    let first = format!("g-{}", id.simple());
    let plan = format!("g-{}", Uuid::new_v4());
    let explore = format!("g-{}", Uuid::new_v4());
    let done = format!("g-{}", Uuid::new_v4());
    edit_group(tx, board, &first, 1, 1, "Getting started", "#579bfc")
        .map_err(|_| "Cannot name group")?;
    for (revision, group, title, color) in [
        (2, &plan, "Plan your first project", "#784bd1"),
        (3, &explore, "Explore Boardcraft", "#ff642e"),
        (4, &done, "Completed", "#00c875"),
    ] {
        create_group(tx, board, group, revision, title, color).map_err(|_| "Cannot add group")?;
    }

    use ColumnKind::*;
    let definitions = [
        (People, "Assigned"),
        (Status, "Status"),
        (Date, "Due"),
        (ProgressTracking, "Progress"),
        (Timeline, "Schedule"),
        (Number, "Hours"),
        (Formula, "Minutes"),
        (Text, "Notes"),
        (Location, "Location"),
        (Dependency, "Depends on"),
        (ConnectBoards, "Related items"),
        (Mirror, "Related status"),
        (Checkbox, "Reviewed"),
        (Rating, "Rating"),
        (Files, "Files"),
        (LongText, "Brief"),
        (Tags, "Tags"),
        (Dropdown, "Priority"),
        (ColorPicker, "Colour"),
        (Link, "Link"),
        (Email, "Email"),
        (Phone, "Phone"),
        (Hour, "Time"),
        (Country, "Country"),
        (Week, "Week"),
        (WorldClock, "World clock"),
        (Doc, "Document"),
        (Vote, "Votes"),
        (TimeTracking, "Time tracking"),
        (ExtractInfo, "Extract hours"),
        (Button, "Button"),
        (AutoNumber, "Sequence"),
        (ItemId, "Item ID"),
        (CreationLog, "Created"),
        (LastUpdated, "Last updated"),
    ]
    .map(|(kind, title)| (kind, title, Uuid::new_v4()));
    let column = |kind| definitions.iter().find(|d| d.0 == kind).unwrap().2;
    for (position, (kind, title, key)) in definitions.iter().copied().enumerate() {
        let mut input = CreateColumn {
            id: key,
            board_revision: 5 + position as i64,
            column_revision: 0,
            title: title.into(),
            kind,
            position: position as i64,
            width: if matches!(kind, Timeline | Location | Text) {
                220
            } else {
                150
            },
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        };
        match kind {
            Formula => {
                input.formula = Some(FormulaSettings {
                    expression: format!("{{{}}} * 60", column(Number)),
                    scope: FormulaScope::AllItems,
                })
            }
            ExtractInfo => {
                input.extraction = Some(ExtractionSettings {
                    source_column_id: column(Text),
                    mode: ExtractionMode::Number,
                    instructions: String::new(),
                })
            }
            Mirror => {
                input.mirror = Some(MirrorSettings {
                    connection_column_id: column(ConnectBoards),
                    targets: vec![MirrorTarget {
                        board_id: id,
                        column_id: column(Status),
                    }],
                    numbers: MirrorNumbers::Sum,
                    done_only: false,
                })
            }
            Dropdown => {
                input.labels = Some(
                    [("high", "High", "#e2445c"), ("normal", "Normal", "#579bfc")]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (key, name, color))| ColumnLabelInput {
                            id: key.into(),
                            name: name.into(),
                            color: color.into(),
                            position: i as i64,
                            state: 0,
                            is_done: None,
                        })
                        .collect(),
                )
            }
            _ => {}
        }
        if kind == ConnectBoards {
            configure_connections(
                tx,
                board,
                &input,
                &ConnectionConfig::new(vec![id], true),
                false,
            )
        } else {
            create_column(tx, board, &input)
        }
        .map_err(|e| format!("Cannot create {title}: {e:?}"))?;
    }

    let mut previous = None;
    for (offset, (group, title, status, city, lat, lon)) in [
        (
            &first,
            "Change the status of this item",
            "working",
            "Brisbane",
            "-27.47",
            "153.03",
        ),
        (
            &first,
            "Add an item of your own",
            "working",
            "Sydney",
            "-33.87",
            "151.21",
        ),
        (
            &plan,
            "Choose a launch date",
            "stuck",
            "Melbourne",
            "-37.81",
            "144.96",
        ),
        (
            &plan,
            "Assign the launch tasks",
            "working",
            "Adelaide",
            "-34.93",
            "138.60",
        ),
        (
            &explore,
            "Drag a card in Kanban",
            "working",
            "Perth",
            "-31.95",
            "115.86",
        ),
        (
            &explore,
            "Find these cities on the Map",
            "done",
            "Darwin",
            "-12.46",
            "130.84",
        ),
        (
            &done,
            "Sign in to Boardcraft",
            "done",
            "Hobart",
            "-42.88",
            "147.33",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let item = crate::ItemId::new(Uuid::new_v4()).unwrap();
        let mut revision = create_group_item(tx, board, group, item, owner, title)
            .map_err(|_| "Cannot add example item")?
            .item
            .revision;
        let day = if status == "done" { -1 } else { offset as i32 };
        let dates=tx.query_one("SELECT to_char(current_date+$1::int,'YYYY-MM-DD'),to_char(current_date+$1::int+1,'YYYY-MM-DD')",&[&day]).map_err(|_|"Cannot set example dates")?;
        let end: String = dates.get(1);
        let hours = offset + 1;
        use CellValue as V;
        for value in [
            V::Status(Some(status.into())),
            V::People(Some(PeopleValue::new(vec![owner.to_string()]))),
            V::Date(Some(DateValue::new(end.clone(), None))),
            V::Timeline(Some(TimelineValue::new(dates.get(0), end))),
            V::Location(Some(LocationValue::new(
                city.into(),
                lat.into(),
                lon.into(),
            ))),
            V::Number(Some(hours.to_string())),
            V::Text(Some(format!("Estimate: {hours} h"))),
            V::Checkbox(Some(status == "done")),
            V::Rating(Some((1 + offset % 5).to_string())),
            V::Country(Some(CountryValue::new("AU".into(), "Australia".into()))),
            V::Dropdown(Some(DropdownValue::new(vec![
                if offset < 2 { "high" } else { "normal" }.into(),
            ]))),
        ] {
            let kind = value.kind();
            revision = save_cell(tx, board, column(kind), item, revision, value)
                .map_err(|e| format!("Cannot save {kind:?}: {e:?}"))?
                .0
                .revision;
        }
        if let Some(target) = previous
            && (offset == 1 || offset == 3)
        {
            for kind in [Dependency, ConnectBoards] {
                let key = column(kind);
                let current = read_connection_cell(tx, board, key, item)
                    .map_err(|_| "Cannot read connections")?;
                save_board_connections(
                    tx,
                    board,
                    key,
                    item,
                    &SaveBoardConnections::new(
                        current.item_revision,
                        current.column_revision,
                        vec![target],
                    ),
                    &[id],
                )
                .map_err(|_| "Cannot link example items")?;
            }
        }
        previous = Some(item.as_uuid());
    }
    // The catalog creates the main table on the first save.
    for (name, kind) in [
        ("Kanban", "kanban"),
        ("Calendar", "calendar"),
        ("Timeline", "timeline"),
        ("Gantt", "gantt"),
        ("Map", "map"),
        ("Charts", "charts"),
        ("Form", "form"),
    ] {
        let mut settings = ViewSettings::default();
        match kind {
            "kanban" => settings.status_column_id = Some(column(Status)),
            "map" => settings.location_column_id = Some(column(Location)),
            "calendar" => settings.date_column_id = Some(column(Date)),
            "timeline" | "gantt" => settings.date_column_id = Some(column(Timeline)),
            "charts" => settings.chart_widgets.push(ChartWidgetDefinition {
                id: "status".into(),
                name: "Items by status".into(),
                kind: ChartWidgetKind::Bar,
                breakdown_column_id: Some(column(Status).to_string()),
                ..Default::default()
            }),
            _ => {}
        }
        save_board_view(
            tx,
            board,
            owner,
            true,
            VisualViewDraft {
                id: Uuid::new_v4(),
                name: name.into(),
                expected_revision: 0,
                kind: kind.into(),
                settings,
            },
        )
        .map_err(|e| format!("Cannot create {name}: {e:?}"))?;
    }
    Ok(id)
}
