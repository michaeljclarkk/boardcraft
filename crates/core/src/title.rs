//! Shared title rules. Limits count UTF-16 code units, not Unicode scalars or
//! bytes, so client-side checks agree with the backend.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameError {
    BlankTitle,
    TitleTooLong,
    MissingItem(ItemId),
}

use crate::ItemId;

/// Only direct edits use this rule; loading an existing title preserves its spelling.
pub fn interactive_title(draft: &str) -> Result<&str, RenameError> {
    let title = draft.trim();
    if title.is_empty() {
        Err(RenameError::BlankTitle)
    } else if title.encode_utf16().nth(255).is_some() {
        Err(RenameError::TitleTooLong)
    } else {
        Ok(title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_count_utf16_code_units_after_trimming() {
        assert_eq!(
            interactive_title("  Product launch  "),
            Ok("Product launch")
        );
        assert_eq!(interactive_title(" \t\n"), Err(RenameError::BlankTitle));

        let maximum = format!("{}!", "🪴".repeat(127));
        assert_eq!(maximum.encode_utf16().count(), 255);
        assert_eq!(
            interactive_title(&format!("  {maximum}  ")),
            Ok(maximum.as_str())
        );

        let oversized = "🪴".repeat(128);
        assert_eq!(oversized.encode_utf16().count(), 256);
        assert_eq!(
            interactive_title(&oversized),
            Err(RenameError::TitleTooLong)
        );
    }
}
