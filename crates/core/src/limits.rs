//! Canonical upload, update and response limits. Values and units match the
//! existing client/server rules so callers can share the checks without drift.

/// Maximum size of one uploaded or stored file, in bytes.
pub const MAXIMUM_FILE_BYTES: u64 = 500 * 1024 * 1024;
/// Maximum size described by stored file metadata, in bytes.
pub const MAXIMUM_STORED_FILE_BYTES: u64 = MAXIMUM_FILE_BYTES;
/// Number of files in one Files page.
pub const FILE_PAGE_SIZE: u32 = 50;
/// Maximum number of files attached to one item update.
pub const MAX_POST_ATTACHMENTS: usize = 20;
/// Maximum total size of the files attached to one item update, in bytes.
pub const POST_ATTACHMENTS_LIMIT: usize = MAXIMUM_FILE_BYTES as usize;
/// Maximum item-update authoring source length, in UTF-16 code units.
pub const POST_BODY_LIMIT: usize = 100_000;
/// Maximum rendered item-update HTML length, in UTF-16 code units.
pub const POST_RENDER_LIMIT: usize = 500_000;
/// Number of top-level updates or replies in one conversation page.
pub const POST_PAGE_SIZE: u32 = 100;
/// Maximum size of one spreadsheet imported as board items, in bytes.
pub const MAXIMUM_ITEM_IMPORT_BYTES: u64 = 50 * 1024 * 1024;
/// Maximum number of files in one board-form response.
pub const MAXIMUM_FORM_FILES: usize = 10;
/// Maximum total size of the files in one board-form response, in bytes.
pub const MAXIMUM_FORM_UPLOAD_BYTES: usize = 20 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_and_post_limits_match_the_existing_units_and_boundaries() {
        assert_eq!(MAXIMUM_FILE_BYTES, 524_288_000);
        assert_eq!(MAXIMUM_STORED_FILE_BYTES, MAXIMUM_FILE_BYTES);
        assert_eq!(POST_ATTACHMENTS_LIMIT, 524_288_000);
        assert_eq!(MAX_POST_ATTACHMENTS, 20);
        assert_eq!(POST_BODY_LIMIT, 100_000);
        assert_eq!(POST_RENDER_LIMIT, 500_000);
        assert_eq!(POST_PAGE_SIZE, 100);
        assert_eq!(FILE_PAGE_SIZE, 50);
        assert_eq!(MAXIMUM_ITEM_IMPORT_BYTES, 52_428_800);
        assert_eq!(MAXIMUM_FORM_FILES, 10);
        assert_eq!(MAXIMUM_FORM_UPLOAD_BYTES, 20_971_520);
    }
}
