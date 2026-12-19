//! Blocking PostgreSQL operations. Call these on a worker, not the editor thread.
use postgres::{Client, Error};

use crate::{Board, BoardId, Item, ItemId, RenameError, interactive_title};

mod columns;
pub(crate) use columns::chart_values;
pub(crate) use columns::valid_location_coordinate;
pub(crate) use columns::{PROGRESS_VALUE, exact_number, valid_date};
pub(crate) use files::attach_form_file;
pub use files::{content_type, prepare_form_file};
mod connections;
pub use connections::{
    ConnectionCell, ConnectionConfig, ConnectionError, ConnectionLink, SaveBoardConnections,
    configure_connections, read_connection_cell, save_board_connections,
};
pub mod conversations;
mod files;
pub(crate) use columns::set_date_automatic;
pub use columns::{
    AutoNumberSettings, BoardColumn, ButtonColumnSettings, CellValue, ColumnError, ColumnKind,
    ColumnLabelInput, ColumnState, ColumnTable, CountryValue, CreateColumn, DateValue, DocValue,
    DropdownOption, DropdownValue, EmailValue, FormulaScope, FormulaSettings, FormulaValue,
    ItemAuditStamp, LinkValue, LocationValue, MirrorColumnChoice, MirrorNumbers, MirrorSettings,
    MirrorTarget, MirrorValue, MirroredValue, PeopleValue, PhoneValue, ProgressTrackingSettings,
    ProgressWeight, StatusCompletionLabel, TagsValue, TimelineValue, TypedCell, UserDateFormat,
    UserPresentation, UserTimeFormat, VoteValue, change_column_state, create_column, current_cell,
    hydrate_mirror_cells, list_tags, read_column_structure, read_column_window, read_columns,
    read_inactive_column_window, read_mirror_column_choices, read_mirror_connection_boards,
    read_search_columns, read_user_presentation, read_visible_column_window, reorder_columns,
    save_cell, save_dropdown_options,
};
pub use columns::{
    ChangeTimeSession, TimeSessionAction, TimeTrackingError, TimeTrackingValue, TrackedHistory,
    TrackedSession, change_time_session, read_time_tracking_history,
};
mod status_defaults;
pub use columns::{
    EXTRACTION_NOT_CONFIGURED_MESSAGE, ExtractionError, ExtractionMode, ExtractionResult,
    ExtractionSettings, run_extraction, save_extracted_value,
};
pub use files::{
    FileEntry, FileError, FilePage, RemoveColumnFile, UploadColumnFile, UploadItemFile, read_file,
    read_files, read_item_file, read_item_files, remove_file, remove_item_file, upload_file,
    upload_item_file,
};
pub use status_defaults::{
    StatusDefaultLabel, StatusDefaults, StatusDefaultsError, read_status_defaults,
    save_status_defaults,
};
mod group_fields;
pub use group_fields::{create_group, edit_group};
mod group_lifecycle;
mod group_order;
pub mod item_import;
pub mod monday;
pub use item_import::ItemImportError;
mod main_table;
pub use group_order::reorder_groups;
pub(crate) use main_table::summary_rows_for;
pub use main_table::{
    GroupColumnSummary, load_main_table_structure_summaries, load_main_table_summaries,
    load_subitem_counts, set_main_table_fold,
};
mod duplicate;
mod lifecycle;
pub use duplicate::duplicate_board_structure;
pub use group_lifecycle::{
    archived_groups, delete_group, deleted_groups, recovery_groups, transition_group,
};
pub use lifecycle::{
    ArchivePage, Lifecycle, RecoveryColumn, RootCommand, archive_page, archive_selected_roots,
    delete_selected_roots, recovery_columns, search_recovery_inventory, search_recovery_items,
    transition_root, trash_page,
};
mod reorder;
mod selection_move;
pub use reorder::{Reorder, ReorderError, reorder_group_item};
pub use selection_move::{SelectionMove, move_selected_items};
mod selection_tools;
pub use columns::read_selection_columns;
pub use selection_tools::{
    ColumnMapping, SelectionChange, SelectionTool, SelectionToolError, change_selection,
    export_board_file, export_selection,
};
pub mod integrations;

/// Apply each schema change and record its version in the same transaction.
/// The legacy migration table is renamed in place so existing databases keep
/// their applied versions and upgrade without replaying migrations.
pub fn migrate(client: &mut Client) -> Result<(), Error> {
    let mut tx = client.transaction()?;
    tx.batch_execute(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.board.migrations'));
         DO $$
         BEGIN
             IF to_regclass('rustday_migrations') IS NOT NULL THEN
                 IF to_regclass('boardcraft_migrations') IS NULL THEN
                     ALTER TABLE rustday_migrations RENAME TO boardcraft_migrations;
                 ELSE
                     INSERT INTO boardcraft_migrations
                         SELECT version FROM rustday_migrations
                         ON CONFLICT (version) DO NOTHING;
                     DROP TABLE rustday_migrations;
                 END IF;
             END IF;
         END $$;
         CREATE TABLE IF NOT EXISTS boardcraft_migrations (version integer PRIMARY KEY)",
    )?;
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version = 1",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0001_boards.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (1)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version = 2",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0002_item_revision.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (2)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version = 3",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0003_board_groups.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (3)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version = 4",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0004_item_creation.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (4)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=5",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0005_item_group_move.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (5)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=6",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0006_group_reorder.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (6)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=7",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0007_selection_move.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (7)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=8",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0008_root_lifecycle.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (8)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=9",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0009_group_lifecycle.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (9)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=10",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0010_group_colour.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (10)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=11",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0011_main_table.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (11)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=12",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0012_selected_root_archive.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (12)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=13",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0013_root_trash.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (13)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=14",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0014_saved_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (14)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=15",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0015_automations.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (15)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=16",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0016_inbox_notifications.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (16)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=17",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0017_status_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (17)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=18",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0018_item_activity.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (18)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=19",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0019_automation_engine.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (19)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=20",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0020_saved_view_filters.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (20)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=21",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0021_status_labels.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (21)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=22",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0022_shared_cell_revision.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (22)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=23",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0023_columns_and_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (23)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=24",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0024_number_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (24)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=25",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0025_checkbox_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (25)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=26",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0026_date_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (26)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=27",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0027_personal_date_presentation.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (27)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=28",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0028_long_text_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (28)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=29",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0029_rating_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (29)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=30",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0030_color_picker_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (30)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=31",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0031_link_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (31)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=32",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0032_email_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (32)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=33",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0033_phone_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (33)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=34",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0034_hour_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (34)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=35",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0035_country_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (35)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=36",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0036_week_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (36)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=37",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0037_location_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (37)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=38",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0038_timeline_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (38)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=39",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0039_world_clock_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (39)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=40",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0040_doc_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (40)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=41",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0041_vote_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (41)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=42",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0042_item_id_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (42)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=43",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0043_audit_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (43)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=44",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0044_auto_number_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (44)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=45",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0045_button_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (45)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=46",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0046_people_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (46)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=47",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0047_dropdown_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (47)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=48",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0048_dropdown_option_order.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (48)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=49",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0049_tags_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (49)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=50",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0050_files_cells.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (50)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=51",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0051_board_connections.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (51)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=52",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0052_retained_connection_text.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (52)", &[])?;
    }
    // Version 53 provisioned account settings on existing installations.
    // The host now runs that migration after creating the account tables.
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=54",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0054_item_parents.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (54)", &[])?;
    }
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_migrations WHERE version=55",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0055_progress_tracking.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (55)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=56", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0056_formula_columns.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (56)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=57", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0057_mirror_columns.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (57)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=58", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0058_time_tracking_sessions.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (58)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=59", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0059_dependency_columns.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (59)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=60", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0060_extract_info_columns.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (60)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=61", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0061_item_imports.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (61)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=62", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0062_file_purge.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (62)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=63", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0063_notification_deliveries.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (63)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=64", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0064_item_import_leases.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (64)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=65", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0065_monday_imports.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (65)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=66", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0066_status_label_state.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (66)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=67", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0067_account_status_defaults.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (67)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=68", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0068_selection_tools.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (68)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=69", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0069_item_source_id.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (69)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=70", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0070_board_integrations.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (70)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=71", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0071_map_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (71)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=72", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0072_map_configuration_note.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (72)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=73", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0073_map_settings.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (73)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=74", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0074_kanban_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (74)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=75", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0075_calendar_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (75)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=76", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0076_interval_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (76)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=77", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0077_chart_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (77)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=78", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0078_form_views.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (78)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=79", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0079_view_catalog.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (79)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=80", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0080_item_conversations.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (80)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=81", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0081_update_composer.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (81)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=82", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0082_post_rendered_content.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (82)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=83", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0083_item_captured_activity.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (83)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=84", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0084_active_child_order.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (84)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=85", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0085_file_capacity.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (85)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=86", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0086_historical_update_body.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (86)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=87", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0087_monday_source_keys.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (87)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=88", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0088_imported_relationships.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (88)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=89", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!(
            "../migrations/0089_notification_reactions.sql"
        ))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (89)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=90", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0090_board_activity.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (90)", &[])?;
    }
    if tx
        .query_opt("SELECT 1 FROM boardcraft_migrations WHERE version=91", &[])?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0091_activity_identity.sql"))?;
        tx.execute("INSERT INTO boardcraft_migrations VALUES (91)", &[])?;
    }
    tx.commit()
}

/// Create a board snapshot without rewriting IDs, titles or row order.
pub fn create_board(client: &mut Client, board: &Board) -> Result<(), Error> {
    let mut tx = client.transaction()?;
    tx.execute("INSERT INTO boards (id) VALUES ($1)", &[&board.id.0])?;
    tx.execute(
        "INSERT INTO board_columns(board_id) VALUES ($1)",
        &[&board.id.0],
    )?;
    tx.execute("INSERT INTO board_groups (board_id,id,name,position,active) VALUES ($1,'main','Items',0,true)", &[&board.id.0])?;
    let ids: Vec<_> = board.items.iter().map(|item| item.id.0).collect();
    let titles: Vec<_> = board.items.iter().map(|item| item.title.as_str()).collect();
    tx.execute(
        "INSERT INTO board_items (board_id, id, title, position)
         SELECT $1, id, title, n - 1 FROM unnest($2::uuid[], $3::text[])
         WITH ORDINALITY AS items(id, title, n)",
        &[&board.id.0, &ids, &titles],
    )?;
    tx.commit()
}

/// Create the empty structure used by an interactive board. The Item column is
/// fixed by the board model; only additional columns need rows in board_columns.
/// The caller publishes the board's policy in this same transaction.
pub fn create_empty_board(tx: &mut postgres::Transaction<'_>, id: BoardId) -> Result<bool, Error> {
    if tx.execute(
        "INSERT INTO boards (id) VALUES ($1) ON CONFLICT (id) DO NOTHING",
        &[&id.0],
    )? == 0
    {
        return Ok(false);
    }
    let group = format!("g-{}", id.0.simple());
    tx.execute(
        "INSERT INTO board_groups (board_id,id,name,colour,position,active)
         VALUES ($1,$2,'New group','#00c875',0,true)",
        &[&id.0, &group],
    )?;
    Ok(true)
}

pub fn load_board(client: &mut Client, id: BoardId) -> Result<Option<Board>, Error> {
    Ok(load_items(client, id)?.map(|rows| Board {
        id,
        items: rows
            .into_iter()
            .map(|row| Item {
                id: row.id,
                title: row.title,
            })
            .collect(),
    }))
}

#[derive(Clone)]
pub struct StoredItem {
    pub id: ItemId,
    pub title: String,
    pub revision: i64,
    /// Set when this row is a subitem; roots have none.
    pub parent_item_id: Option<uuid::Uuid>,
    /// Root item updates which are not deleted, as shown on the row bubble.
    pub update_count: u32,
}

pub enum CreateError {
    InvalidGroup,
    InvalidTitle,
    Collision,
    Database(Error),
}

pub struct GroupItem {
    pub created: bool,
    pub group_id: String,
    pub item: StoredItem,
}

// Compatible for appends and group moves, exclusive against a reorder. Always
// take this before any group/item lock; these writers do not advance the board revision.
fn lock_structure_writer(tx: &mut postgres::Transaction<'_>, board: BoardId) -> Result<(), Error> {
    tx.query_opt("SELECT id FROM boards WHERE id=$1 FOR SHARE", &[&board.0])?;
    Ok(())
}

fn group_item(row: postgres::Row, id: ItemId, created: bool) -> GroupItem {
    GroupItem {
        created,
        group_id: row.get("group_id"),
        item: StoredItem {
            id,
            title: row.get("title"),
            revision: row.get("revision"),
            parent_item_id: row.get("parent_item_id"),
            update_count: row
                .try_get::<_, i32>("update_count")
                .ok()
                .and_then(|count| u32::try_from(count).ok())
                .unwrap_or(0),
        },
    }
}

/// The caller holds current write access through commit. Lock the group before
/// reading its tail so concurrent creators allocate distinct append positions.
pub fn create_group_item(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    group: &str,
    item: ItemId,
    creator: uuid::Uuid,
    draft: &str,
) -> Result<GroupItem, CreateError> {
    use CreateError::*;
    lock_structure_writer(tx, board).map_err(Database)?;
    if tx
        .query_opt(
            "SELECT id FROM board_groups WHERE board_id=$1 AND id=$2 AND active FOR UPDATE",
            &[&board.0, &group],
        )
        .map_err(Database)?
        .is_none()
    {
        return Err(InvalidGroup);
    }
    let title = interactive_title(draft).map_err(|_| InvalidTitle)?;
    let inserted = tx.query_opt("INSERT INTO board_items(id,board_id,group_id,creation_group_id,created_by,title,creation_title,position)
        SELECT $1,$2,$3,$3,$4,$5,$5,COALESCE(max(position)+1,0) FROM board_items WHERE board_id=$2 AND group_id=$3
        ON CONFLICT (id) DO NOTHING RETURNING group_id,title,revision,parent_item_id", &[&item.0,&board.0,&group,&creator,&title]).map_err(Database)?;
    let created = inserted.is_some();
    let row = match inserted {
        Some(row) => row,
        None => tx.query_opt("SELECT i.group_id,i.title,i.revision,i.parent_item_id,coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.id=$1 AND i.board_id=$2 AND creation_group_id=$3 AND created_by=$4 AND creation_title=$5 AND i.parent_item_id IS NULL AND g.active AND i.state=0 FOR SHARE",
            &[&item.0,&board.0,&group,&creator,&title]).map_err(Database)?.ok_or(Collision)?,
    };
    Ok(group_item(row, item, created))
}

/// Append one subitem under an accepted root in the same group.
pub fn create_subitem(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    parent: ItemId,
    item: ItemId,
    creator: uuid::Uuid,
    draft: &str,
) -> Result<GroupItem, CreateError> {
    use CreateError::*;
    lock_structure_writer(tx, board).map_err(Database)?;
    let parent_row = tx
        .query_opt(
            "SELECT i.group_id FROM board_items i JOIN board_groups g
             ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
             WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND i.parent_item_id IS NULL
             FOR UPDATE OF i FOR SHARE OF g",
            &[&board.0, &parent.0],
        )
        .map_err(Database)?
        .ok_or(InvalidGroup)?;
    let group: String = parent_row.get(0);
    let title = interactive_title(draft).map_err(|_| InvalidTitle)?;
    let inserted = tx
        .query_opt(
            "INSERT INTO board_items(id,board_id,group_id,creation_group_id,created_by,title,creation_title,position,parent_item_id)
             SELECT $1,$2,$3,$3,$4,$5,$5,COALESCE(max(position)+1,0),$6 FROM board_items
             WHERE board_id=$2 AND group_id=$3 AND parent_item_id=$6
             ON CONFLICT (id) DO NOTHING RETURNING group_id,title,revision,parent_item_id",
            &[&item.0, &board.0, &group, &creator, &title, &parent.0],
        )
        .map_err(Database)?;
    let created = inserted.is_some();
    let row = match inserted {
        Some(row) => row,
        None => tx
            .query_opt(
                "SELECT i.group_id,i.title,i.revision,i.parent_item_id,coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count FROM board_items i
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE i.id=$1 AND i.board_id=$2 AND creation_group_id=$3 AND created_by=$4
                   AND creation_title=$5 AND i.parent_item_id=$6 AND g.active AND i.state=0 FOR SHARE",
                &[&item.0, &board.0, &group, &creator, &title, &parent.0],
            )
            .map_err(Database)?
            .ok_or(Collision)?,
    };
    Ok(group_item(row, item, created))
}

pub enum MoveError {
    MissingItem,
    InvalidGroup,
    Conflict,
    Database(Error),
}

/// A direct child relocated because its parent changed group.
pub struct MovedChild {
    pub id: uuid::Uuid,
    pub previous_group: String,
}

/// Relocate the direct children of each changed parent into the parent's new
/// group. Content, lifecycle and relative order are untouched: only the group
/// and its shared revision move, exactly as the product's transition
/// completion does for a same-board move.
pub(crate) fn cascade_children(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    parents: &[uuid::Uuid],
    destination: &str,
) -> Result<Vec<MovedChild>, Error> {
    if parents.is_empty() {
        return Ok(Vec::new());
    }
    let parents = parents.to_vec();
    let children = tx.query(
        "SELECT id,group_id FROM board_items
         WHERE board_id=$1 AND parent_item_id=ANY($2) AND group_id IS DISTINCT FROM $3
         ORDER BY position,created_at NULLS FIRST,id FOR UPDATE",
        &[&board.0, &parents, &destination],
    )?;
    if children.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<uuid::Uuid> = children.iter().map(|row| row.get(0)).collect();
    tx.execute(
        "UPDATE board_items SET group_id=$3,revision=revision+1,group_revision=revision+1
         WHERE board_id=$1 AND id=ANY($2)",
        &[&board.0, &ids, &destination],
    )?;
    Ok(children
        .into_iter()
        .map(|row| MovedChild {
            id: row.get(0),
            previous_group: row.get(1),
        })
        .collect())
}

/// Move the existing row within the caller's authorized transaction. The
/// group stamp, unlike equality of group IDs, detects an intervening round trip.
pub fn move_group_item(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    item: ItemId,
    destination: &str,
    expected: i64,
) -> Result<GroupItem, MoveError> {
    move_group_item_with_previous(tx, board, item, destination, expected).map(|(saved, _, _)| saved)
}

/// The accepted move also names the group the item left, plus every direct
/// child that followed it, so history sees the whole subtree.
pub fn move_group_item_with_previous(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    item: ItemId,
    destination: &str,
    expected: i64,
) -> Result<(GroupItem, String, Vec<MovedChild>), MoveError> {
    use MoveError::*;
    lock_structure_writer(tx, board).map_err(Database)?;
    let mut row = tx.query_opt("SELECT i.group_id,i.title,i.revision,i.group_revision,i.parent_item_id,coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0 FOR UPDATE OF i FOR SHARE OF g", &[&board.0,&item.0]).map_err(Database)?.ok_or(MissingItem)?;
    let update_count = u32::try_from(row.get::<_, i32>("update_count")).unwrap_or(0);
    tx.query_opt(
        "SELECT id FROM board_groups WHERE board_id=$1 AND id=$2 AND active FOR SHARE",
        &[&board.0, &destination],
    )
    .map_err(Database)?
    .ok_or(InvalidGroup)?;
    if !(row.get::<_, i64>("group_revision")..=row.get::<_, i64>("revision")).contains(&expected) {
        return Err(Conflict);
    }
    let previous: String = row.get("group_id");
    let mut moved_children = Vec::new();
    if previous != destination {
        row = tx.query_one("UPDATE board_items SET group_id=$3,revision=revision+1,group_revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING group_id,title,revision,parent_item_id", &[&board.0,&item.0,&destination]).map_err(Database)?;
        moved_children = cascade_children(tx, board, &[item.0], destination).map_err(Database)?;
    }
    let mut saved = group_item(row, item, false);
    saved.item.update_count = update_count;
    Ok((saved, previous, moved_children))
}

pub fn load_items(
    client: &mut impl postgres::GenericClient,
    id: BoardId,
) -> Result<Option<Vec<StoredItem>>, Error> {
    // One snapshot; the outer join distinguishes an empty board from an absent one.
    let rows = client.query(
        "SELECT i.id, i.title, i.revision, i.parent_item_id,
                coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM boards b
         LEFT JOIN board_groups g ON g.board_id=b.id AND g.active
         LEFT JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id) AND i.state=0
         LEFT JOIN board_items p ON (p.board_id,p.id)=(i.board_id,i.parent_item_id)
         WHERE b.id=$1 ORDER BY g.position,g.id,coalesce(p.position,i.position),
             coalesce(p.created_at,i.created_at) NULLS FIRST,(i.parent_item_id IS NOT NULL),
             i.position,i.created_at NULLS FIRST,i.id",
        &[&id.0],
    )?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(uuid) = row.try_get(0)? {
            items.push(StoredItem {
                id: ItemId(uuid),
                title: row.try_get(1)?,
                revision: row.try_get(2)?,
                parent_item_id: row.try_get(3)?,
                update_count: u32::try_from(row.try_get::<_, i32>(4)?).unwrap_or(0),
            });
        }
    }
    Ok(Some(items))
}

#[derive(Clone)]
pub struct ItemGroup {
    pub collapsed: bool,
    pub revision: i64,
    pub id: String,
    pub name: String,
    pub colour: String,
    pub item_count: usize,
    pub subitem_count: usize,
    pub items: Vec<StoredItem>,
}

pub const GROUPED_ROW_LIMIT: i64 = 500;
const MAIN_TABLE_GROUP_LIMIT: i64 = 500;

pub enum GroupReadError {
    Missing,
    TooLarge,
    Database(Error),
}

/// One ordered snapshot. An empty group consumes one row of the projection budget.
pub fn load_groups(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
) -> Result<Vec<ItemGroup>, GroupReadError> {
    load_group_snapshot(client, board).map(|(_, groups)| groups)
}

pub fn load_group_snapshot(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
) -> Result<(i64, Vec<ItemGroup>), GroupReadError> {
    load_main_table(client, board).map(|(board_revision, _, groups)| (board_revision, groups))
}

pub fn load_main_table(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
) -> Result<(i64, i64, Vec<ItemGroup>), GroupReadError> {
    let rows = client
        .query(
            "SELECT g.id, g.name, i.id, i.title, i.revision, b.revision, g.colour, g.revision,
                coalesce(v.revision,1), f.group_id IS NOT NULL, i.parent_item_id,
                coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM boards b
         LEFT JOIN main_tables v ON v.board_id=b.id
         LEFT JOIN board_groups g ON g.board_id=b.id AND g.active
         LEFT JOIN main_table_folds f ON (f.board_id,f.group_id)=(g.board_id,g.id)
         LEFT JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id) AND i.state=0
         LEFT JOIN board_items p ON (p.board_id,p.id)=(i.board_id,i.parent_item_id)
         WHERE b.id=$1 ORDER BY g.position,g.id,coalesce(p.position,i.position),
             coalesce(p.created_at,i.created_at) NULLS FIRST,(i.parent_item_id IS NOT NULL),
             i.position,i.created_at NULLS FIRST,i.id LIMIT $2",
            &[&board.0, &(GROUPED_ROW_LIMIT + 1)],
        )
        .map_err(GroupReadError::Database)?;
    if rows.is_empty() {
        return Err(GroupReadError::Missing);
    }
    if rows.len() > GROUPED_ROW_LIMIT as usize {
        return Err(GroupReadError::TooLarge);
    }
    let mut groups: Vec<ItemGroup> = Vec::new();
    let revision = rows[0].get(5);
    let view_revision = rows[0].get(8);
    for row in rows {
        let Some(id) = row.get::<_, Option<String>>(0) else {
            continue;
        };
        if groups.last().is_none_or(|g| g.id != id) {
            groups.push(ItemGroup {
                collapsed: row.get(9),
                id,
                name: row.get(1),
                colour: row.get(6),
                revision: row.get(7),
                item_count: 0,
                subitem_count: 0,
                items: Vec::new(),
            });
        }
        if let Some(id) = row.get(2) {
            let parent_item_id: Option<uuid::Uuid> = row.get(10);
            let group = groups.last_mut().unwrap();
            group.items.push(StoredItem {
                id: ItemId(id),
                title: row.get(3),
                revision: row.get(4),
                parent_item_id,
                update_count: u32::try_from(row.get::<_, i32>(11)).unwrap_or(0),
            });
            group.item_count += 1;
            if parent_item_id.is_some() {
                group.subitem_count += 1;
            }
        }
    }
    Ok((revision, view_revision, groups))
}

// The structure and its pages must count and order the exact same matching rows.
// The application filters roots and then reads each matching root's children, so a
// subitem follows its parent through search and filters regardless of its own
// values. Resolving the row's root here keeps every read (structure, page,
// summaries, revision and range selection) on that one rule.
pub(crate) const MAIN_TABLE_SEARCH_MATCH: &str = "($2::text = '' OR EXISTS (
    SELECT 1 FROM board_items r
    WHERE r.board_id=$1 AND r.id=coalesce(i.parent_item_id,i.id) AND r.parent_item_id IS NULL
      AND (strpos(lower(r.title), lower($2)) > 0 OR EXISTS (
        SELECT 1 FROM item_cells c
        JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id)
             AND col.kind='tags' AND col.state=0
        CROSS JOIN LATERAL unnest(c.label_ids) AS tag(value)
        WHERE c.board_id=$1 AND c.item_id=r.id AND c.kind='tags'
          AND strpos(lower('#' || tag.value), lower($2)) > 0
    ))))";

pub(crate) const PRIMARY_MAIN_TABLE_STATUS: &str = "WITH primary_status AS (
    SELECT id FROM board_columns
    WHERE board_id=$1 AND kind='status' AND state=0 ORDER BY position,id LIMIT 1
)";

pub(crate) const MAIN_TABLE_FILTER_MATCH: &str = "(cardinality($5::text[]) = 0 OR EXISTS (
        SELECT 1 FROM board_items r WHERE r.board_id=$1
           AND r.id=coalesce(i.parent_item_id,i.id) AND r.group_id = ANY($5)))
    AND (NOT ($4::boolean OR cardinality($3::text[]) > 0) OR EXISTS (
        SELECT 1 FROM board_items r
        JOIN primary_status s ON true
        LEFT JOIN item_cells c ON c.board_id=$1 AND c.column_id=s.id AND c.item_id=r.id
        WHERE r.board_id=$1 AND r.id=coalesce(i.parent_item_id,i.id) AND r.parent_item_id IS NULL
          AND CASE WHEN $4 THEN c.value IS NULL ELSE c.value = ANY($3) END
    ))";

const MAIN_TABLE_ROW_ORDER: &str = "g.position,g.id,coalesce(p.position,i.position),
    coalesce(p.created_at,i.created_at) NULLS FIRST,(i.parent_item_id IS NOT NULL),
    i.position,i.created_at NULLS FIRST,i.id";

/// Cell edits can change the matching rows without a board revision change.
/// Read this with the structure or window in the same snapshot.
pub fn main_table_search_revision(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    search: &str,
) -> Result<Option<uuid::Uuid>, postgres::Error> {
    main_table_filter_revision(client, board, search, &crate::views::ViewFilters::default())
}

pub fn main_table_filter_revision(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    search: &str,
    filters: &crate::views::ViewFilters,
) -> Result<Option<uuid::Uuid>, postgres::Error> {
    if search.is_empty() && *filters == crate::views::ViewFilters::default() {
        return Ok(None);
    }
    let row = client.query_one(
        format!(
            "{PRIMARY_MAIN_TABLE_STATUS}
             SELECT md5(coalesce(string_agg(jsonb_build_array(g.id,i.id,i.revision)::text, ''
                        ORDER BY {MAIN_TABLE_ROW_ORDER}), ''))::uuid
             FROM board_groups g
             JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
             LEFT JOIN board_items p ON (p.board_id,p.id)=(i.board_id,i.parent_item_id)
             WHERE g.board_id=$1 AND g.active AND i.state=0
               AND {MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}"
        )
        .as_str(),
        &[
            &board.0,
            &search,
            &filters.status_values,
            &filters.include_empty_status,
            &filters.group_ids,
        ],
    )?;
    row.try_get(0).map(Some)
}

/// Preserve the main table's order and matching extent without returning item values.
pub fn load_main_table_structure(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    search: &str,
) -> Result<(i64, i64, Vec<ItemGroup>), GroupReadError> {
    load_main_table_structure_with_filters(
        client,
        board,
        search,
        &crate::views::ViewFilters::default(),
    )
}

pub fn load_main_table_structure_with_filters(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    search: &str,
    filters: &crate::views::ViewFilters,
) -> Result<(i64, i64, Vec<ItemGroup>), GroupReadError> {
    let rows = client
        .query(
            format!(
                "{PRIMARY_MAIN_TABLE_STATUS}
             SELECT g.id, g.name, g.colour, g.revision, f.group_id IS NOT NULL,
                    b.revision, coalesce(v.revision,1), count(i.id),
                    count(i.id) FILTER (WHERE i.parent_item_id IS NOT NULL)
             FROM boards b
             LEFT JOIN main_tables v ON v.board_id=b.id
             LEFT JOIN board_groups g ON g.board_id=b.id AND g.active
             LEFT JOIN main_table_folds f ON (f.board_id,f.group_id)=(g.board_id,g.id)
             LEFT JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id) AND i.state=0
                  AND {MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}
             WHERE b.id=$1
             GROUP BY g.id,g.name,g.colour,g.revision,g.position,f.group_id,b.revision,v.revision
             ORDER BY g.position,g.id LIMIT $6"
            )
            .as_str(),
            &[
                &board.0,
                &search,
                &filters.status_values,
                &filters.include_empty_status,
                &filters.group_ids,
                &(MAIN_TABLE_GROUP_LIMIT + 1),
            ],
        )
        .map_err(GroupReadError::Database)?;
    let first = rows.first().ok_or(GroupReadError::Missing)?;
    let revision = first.get(5);
    let view_revision = first.get(6);
    if rows.len() > MAIN_TABLE_GROUP_LIMIT as usize {
        return Err(GroupReadError::TooLarge);
    }
    let mut groups = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(id) = row.get::<_, Option<String>>(0) else {
            continue;
        };
        let item_count: i64 = row.get(7);
        let subitem_count: i64 = row.get(8);
        groups.push(ItemGroup {
            id,
            name: row.get(1),
            colour: row.get(2),
            revision: row.get(3),
            collapsed: row.get(4),
            item_count: item_count as usize,
            subitem_count: subitem_count as usize,
            items: Vec::new(),
        });
    }
    Ok((revision, view_revision, groups))
}

/// Read a bounded slice of the same active-item order used by the table structure.
pub fn load_main_table_window(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    offset: i64,
    limit: i64,
    search: &str,
) -> Result<(i64, i64, Vec<StoredItem>), GroupReadError> {
    let (board_revision, view_revision, _, items) = load_main_table_window_with_filters(
        client,
        board,
        offset,
        limit,
        search,
        &crate::views::ViewFilters::default(),
        None,
    )?;
    Ok((board_revision, view_revision, items))
}

pub fn load_main_table_window_with_filters(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    offset: i64,
    limit: i64,
    search: &str,
    filters: &crate::views::ViewFilters,
    item: Option<uuid::Uuid>,
) -> Result<(i64, i64, i64, Vec<StoredItem>), GroupReadError> {
    let version = client
        .query_opt(
            "SELECT b.revision,coalesce(v.revision,1) FROM boards b
             LEFT JOIN main_tables v ON v.board_id=b.id WHERE b.id=$1",
            &[&board.0],
        )
        .map_err(GroupReadError::Database)?
        .ok_or(GroupReadError::Missing)?;
    let matching = format!(
        "FROM board_groups g
             JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
             LEFT JOIN board_items p ON (p.board_id,p.id)=(i.board_id,i.parent_item_id)
             WHERE g.board_id=$1 AND g.active AND i.state=0
               AND {MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}"
    );
    let mut parameters: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![
        &board.0,
        &search,
        &filters.status_values,
        &filters.include_empty_status,
        &filters.group_ids,
    ];
    let query = if let Some(item) = &item {
        parameters.push(item);
        format!(
            "{PRIMARY_MAIN_TABLE_STATUS}, ranked AS (
                SELECT i.id,i.title,i.revision,i.parent_item_id,
                       coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count,
                       row_number() OVER (ORDER BY {MAIN_TABLE_ROW_ORDER}) - 1 AS ordinal
                {matching}
             )
             SELECT id,title,revision,parent_item_id,ordinal,update_count FROM ranked WHERE id=$6"
        )
    } else {
        parameters.push(&offset);
        parameters.push(&limit);
        format!(
            "{PRIMARY_MAIN_TABLE_STATUS}
             SELECT i.id,i.title,i.revision,i.parent_item_id,
                    coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count {matching}
             ORDER BY {MAIN_TABLE_ROW_ORDER} OFFSET $6 LIMIT $7"
        )
    };
    let rows = client
        .query(query.as_str(), &parameters)
        .map_err(GroupReadError::Database)?;
    let offset = if item.is_some() {
        rows.first().map_or(0, |row| row.get(4))
    } else {
        offset
    };
    let items = rows
        .into_iter()
        .map(|row| StoredItem {
            id: ItemId(row.get(0)),
            title: row.get(1),
            revision: row.get(2),
            parent_item_id: row.get(3),
            update_count: if item.is_some() {
                u32::try_from(row.get::<_, i32>(5)).unwrap_or(0)
            } else {
                u32::try_from(row.get::<_, i32>(4)).unwrap_or(0)
            },
        })
        .collect();
    Ok((version.get(0), version.get(1), offset, items))
}

/// Read the ordered root records the Main-table group checkbox selects.
pub fn load_main_table_group_selection(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    group: &str,
    search: &str,
) -> Result<(i64, i64, Vec<StoredItem>), GroupReadError> {
    const LIMIT: i64 = 10_000;
    let rows = client
        .query(
            format!(
                "SELECT b.revision,coalesce(v.revision,1),i.id,i.title,i.revision,i.parent_item_id,
                        coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0)
                 FROM board_groups g
                 JOIN boards b ON b.id=g.board_id
                 LEFT JOIN main_tables v ON v.board_id=b.id
                 LEFT JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
                      AND i.state=0 AND i.parent_item_id IS NULL AND {MAIN_TABLE_SEARCH_MATCH}
                 WHERE g.board_id=$1 AND g.id=$3 AND g.active
                 ORDER BY i.position,i.created_at NULLS FIRST,i.id LIMIT $4"
            )
            .as_str(),
            &[&board.0, &search, &group, &(LIMIT + 1)],
        )
        .map_err(GroupReadError::Database)?;
    let first = rows.first().ok_or(GroupReadError::Missing)?;
    if rows.len() > LIMIT as usize {
        return Err(GroupReadError::TooLarge);
    }
    let items = rows
        .iter()
        .filter_map(|row| {
            let id = row.get::<_, Option<uuid::Uuid>>(2)?;
            Some(StoredItem {
                id: ItemId(id),
                title: row.get(3),
                revision: row.get(4),
                parent_item_id: row.get(5),
                update_count: u32::try_from(row.get::<_, i32>(6)).unwrap_or(0),
            })
        })
        .collect();
    Ok((first.get(0), first.get(1), items))
}

pub enum SelectionRangeError {
    Missing,
    DifferentParents,
    TooLarge,
    Database(Error),
}

#[non_exhaustive]
pub struct MainTableRangeSelection {
    pub board_revision: i64,
    pub view_revision: i64,
    pub items: Vec<StoredItem>,
    pub groups: Vec<(String, Vec<uuid::Uuid>)>,
}

/// Resolve both endpoints and the intervening active rows in display order.
pub fn load_main_table_range_selection(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    anchor: ItemId,
    target: ItemId,
    search: &str,
) -> Result<MainTableRangeSelection, SelectionRangeError> {
    use SelectionRangeError::*;
    const LIMIT: i64 = 10_000;
    let version = client
        .query_opt(
            "SELECT b.revision,coalesce(v.revision,1) FROM boards b
             LEFT JOIN main_tables v ON v.board_id=b.id WHERE b.id=$1",
            &[&board.0],
        )
        .map_err(Database)?
        .ok_or(Missing)?;
    let endpoints = client
        .query(
            "SELECT i.id,i.parent_item_id FROM board_items i
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
             WHERE i.board_id=$1 AND i.id=ANY($2) AND i.state=0",
            &[&board.0, &vec![anchor.0, target.0]],
        )
        .map_err(Database)?;
    let expected = if anchor == target { 1 } else { 2 };
    if endpoints.len() != expected {
        return Err(Missing);
    }
    let parent: Option<uuid::Uuid> = endpoints[0].get(1);
    if endpoints
        .iter()
        .any(|row| row.get::<_, Option<uuid::Uuid>>(1) != parent)
    {
        return Err(DifferentParents);
    }
    let rows = client
        .query(
            format!(
                "WITH ordered AS (
                     SELECT i.id,i.title,i.revision,g.id AS group_id,
                            coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count,
                            count(*) OVER (PARTITION BY g.id) AS group_count,
                            row_number() OVER (ORDER BY
                                CASE WHEN $5::uuid IS NULL THEN g.position END,
                                CASE WHEN $5::uuid IS NULL THEN g.id END,
                                i.position,i.created_at NULLS FIRST,i.id) AS ordinal
                     FROM board_items i
                     JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
                     WHERE i.board_id=$1 AND i.state=0 AND i.parent_item_id IS NOT DISTINCT FROM $5
                       AND ($5::uuid IS NOT NULL OR {MAIN_TABLE_SEARCH_MATCH})
                       AND ($5::uuid IS NULL OR EXISTS (
                           SELECT 1 FROM board_items p JOIN board_groups pg
                             ON (pg.board_id,pg.id)=(p.board_id,p.group_id) AND pg.active
                           WHERE p.board_id=$1 AND p.id=$5 AND p.state=0))
                 ), bounds AS (
                     SELECT min(ordinal) AS first,max(ordinal) AS last,count(*) AS found
                     FROM ordered WHERE id IN ($3,$4)
                 )
                 SELECT id,title,revision,group_count,group_id,update_count FROM ordered,bounds
                 WHERE found=$6 AND ordinal BETWEEN first AND last ORDER BY ordinal LIMIT $7"
            )
            .as_str(),
            &[
                &board.0,
                &search,
                &anchor.0,
                &target.0,
                &parent,
                &(expected as i64),
                &(LIMIT + 1),
            ],
        )
        .map_err(Database)?;
    if rows.is_empty() {
        return Err(Missing);
    }
    if rows.len() > LIMIT as usize
        || (parent.is_none() && rows.iter().any(|row| row.get::<_, i64>(3) > LIMIT))
    {
        return Err(TooLarge);
    }
    let items = rows
        .iter()
        .map(|row| StoredItem {
            id: ItemId(row.get(0)),
            title: row.get(1),
            revision: row.get(2),
            parent_item_id: parent,
            update_count: u32::try_from(row.get::<_, i32>(5)).unwrap_or(0),
        })
        .collect();
    let groups = if parent.is_none() {
        let touched: Vec<String> = rows
            .iter()
            .map(|row| row.get(4))
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        // Only the two endpoint groups can contribute roots outside the range.
        client
            .query(
                format!(
                    "SELECT g.id,array_agg(i.id ORDER BY i.position,i.created_at NULLS FIRST,i.id)
                     FROM board_groups g
                     JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
                     WHERE g.board_id=$1 AND g.id=ANY($3) AND g.active AND i.state=0
                       AND i.parent_item_id IS NULL AND {MAIN_TABLE_SEARCH_MATCH}
                     GROUP BY g.id,g.position ORDER BY g.position,g.id"
                )
                .as_str(),
                &[&board.0, &search, &touched],
            )
            .map_err(Database)?
            .into_iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect()
    } else {
        Vec::new()
    };
    Ok(MainTableRangeSelection {
        board_revision: version.get(0),
        view_revision: version.get(1),
        items,
        groups,
    })
}

#[derive(Debug)]
pub enum SaveError {
    Rejected(RenameError),
    Conflict { current: String, revision: i64 },
    Database(Error),
}

/// Re-read just the name targeted by a user-requested retry.
pub fn current_item(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    item: ItemId,
) -> Result<StoredItem, SaveError> {
    client
        .query_opt(
            "SELECT i.title,i.revision,i.parent_item_id,
                    coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM board_items i JOIN board_groups g
             ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0",
            &[&board.0, &item.0],
        )
        .and_then(|row| {
            row.map(|r| {
                Ok(StoredItem {
                    id: item,
                    title: r.try_get(0)?,
                    revision: r.try_get(1)?,
                    parent_item_id: r.try_get(2)?,
                    update_count: u32::try_from(r.try_get::<_, i32>(3)?).unwrap_or(0),
                })
            })
            .transpose()
        })
        .map_err(|error| {
            log::error!(
                "current_title board={} item={} sqlstate={:?}",
                board.0,
                item.0,
                error.code()
            );
            SaveError::Database(error)
        })?
        .ok_or(SaveError::Rejected(RenameError::MissingItem(item)))
}

pub fn rename_item(
    client: &mut Client,
    board: BoardId,
    item: ItemId,
    draft: &str,
) -> Result<String, SaveError> {
    save_title(client, board, item, Condition::Any, draft).map(|row| row.title)
}

/// An inline editor must not silently overwrite a title changed since it loaded.
pub fn rename_item_if_current(
    client: &mut Client,
    board: BoardId,
    item: ItemId,
    expected: &str,
    draft: &str,
) -> Result<String, SaveError> {
    save_title(client, board, item, Condition::Title(expected), draft).map(|row| row.title)
}

/// An older positive revision is valid for a name-only edit; a future one is not.
pub fn rename_item_at_revision(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    item: ItemId,
    revision: i64,
    draft: &str,
) -> Result<StoredItem, SaveError> {
    save_title(
        client,
        board,
        item,
        Condition::KnownRevision(revision),
        draft,
    )
}

/// Finish a name-only edit from its entry revision, guarded by the last title
/// actually loaded in this Windows view. Check both on the same locked row.
pub fn finish_name_edit(
    client: &mut Client,
    board: BoardId,
    item: ItemId,
    revision: i64,
    observed: &str,
    raw: &str,
) -> Result<StoredItem, SaveError> {
    save_title(
        client,
        board,
        item,
        Condition::ObservedName(revision, observed),
        raw,
    )
}

enum Condition<'a> {
    Any,
    Title(&'a str),
    KnownRevision(i64),
    ObservedName(i64, &'a str),
}

fn save_title(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    item: ItemId,
    condition: Condition<'_>,
    draft: &str,
) -> Result<StoredItem, SaveError> {
    save_title_with_previous(client, board, item, condition, draft).map(|(_, saved)| saved)
}

pub(crate) fn rename_with_previous(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    item: ItemId,
    revision: i64,
    draft: &str,
) -> Result<(String, StoredItem), SaveError> {
    save_title_with_previous(tx, board, item, Condition::KnownRevision(revision), draft)
}

fn save_title_with_previous(
    client: &mut impl postgres::GenericClient,
    board: BoardId,
    item: ItemId,
    condition: Condition<'_>,
    draft: &str,
) -> Result<(String, StoredItem), SaveError> {
    let title = interactive_title(draft).map_err(SaveError::Rejected)?;
    let fault = |error: Error| {
        log::error!(
            "rename_item board={} item={} sqlstate={:?}",
            board.0,
            item.0,
            error.code()
        );
        SaveError::Database(error)
    };
    let mut tx = client.transaction().map_err(fault)?;
    lock_structure_writer(&mut tx, board).map_err(fault)?;
    let row = tx
        .query_opt(
            "SELECT i.title,i.revision,i.parent_item_id,
                    coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM board_items i JOIN board_groups g
             ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0
             FOR UPDATE OF i FOR SHARE OF g",
            &[&board.0, &item.0],
        )
        .map_err(fault)?
        .ok_or(SaveError::Rejected(RenameError::MissingItem(item)))?;
    let current: String = row.try_get(0).map_err(fault)?;
    let revision: i64 = row.try_get(1).map_err(fault)?;
    let allowed = match condition {
        Condition::Any => true,
        Condition::Title(expected) => expected == current,
        Condition::KnownRevision(r) => (1..=revision).contains(&r),
        Condition::ObservedName(r, observed) => observed == current && (1..=revision).contains(&r),
    };
    if !allowed {
        return Err(SaveError::Conflict { current, revision });
    }
    let mut saved = StoredItem {
        id: item,
        title: current.clone(),
        revision,
        parent_item_id: row.try_get(2).map_err(fault)?,
        update_count: u32::try_from(row.try_get::<_, i32>(3).map_err(fault)?).unwrap_or(0),
    };
    if title != saved.title {
        let updated = tx.query_one(
            "UPDATE board_items SET title = $3, revision = revision + 1 WHERE board_id = $1 AND id = $2 RETURNING title, revision",
            &[&board.0, &item.0, &title],
        ).map_err(fault)?;
        saved.title = updated.try_get(0).map_err(fault)?;
        saved.revision = updated.try_get(1).map_err(fault)?;
    }
    tx.commit().map_err(fault)?;
    Ok((current, saved))
}
