use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

/// Activity values are always text, including strings that look like spreadsheet formulas.
pub fn workbook<'a>(rows: impl Iterator<Item = [&'a str; 8]>) -> std::io::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, xml) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Activity log" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
    ] {
        zip.start_file(name, options)?;
        zip.write_all(xml.as_bytes())?;
    }
    zip.start_file("xl/worksheets/sheet1.xml", options)?;
    zip.write_all(br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#)?;
    let headers = [
        "Date (UTC)",
        "Board",
        "Item",
        "Person",
        "Activity",
        "Field",
        "Previous value",
        "New value",
    ];
    for (index, row) in std::iter::once(headers).chain(rows).enumerate() {
        write!(zip, "<row r=\"{}\">", index + 1)?;
        for (column, value) in row.iter().enumerate() {
            let mut text = String::new();
            let utc;
            let value = if column == 0
                && value.as_bytes().get(10) == Some(&b'T')
                && value.ends_with('Z')
                && value.is_ascii()
                && value.len() >= 20
            {
                utc = format!("{} {}Z", &value[..10], &value[11..19]);
                utc.as_str()
            } else {
                value
            };
            for ch in value.chars().take(32767) {
                match ch {
                    '&' => text.push_str("&amp;"),
                    '<' => text.push_str("&lt;"),
                    '>' => text.push_str("&gt;"),
                    '\t' | '\n' | '\r' => text.push(ch),
                    '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => (),
                    _ => text.push(ch),
                }
            }
            write!(
                zip,
                r#"<c r="{}{}" t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c>"#,
                (b'A' + column as u8) as char,
                index + 1
            )?;
        }
        zip.write_all(b"</row>")?;
    }
    zip.write_all(b"</sheetData></worksheet>")?;
    Ok(zip.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};
    #[test]
    fn activity_export_keeps_text_and_escapes_formula_like_values() {
        let data = super::workbook(std::iter::once([
            "2026-12-17 10:30:00Z",
            "Review",
            "A & B",
            "Ryan",
            "Changed Name",
            "Name",
            "<old>",
            "=1+2",
        ]))
        .unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).unwrap();
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert_eq!(sheet.matches("<row ").count(), 2);
        assert_eq!(sheet.matches("t=\"inlineStr\"").count(), 16);
        assert!(
            sheet.contains("A &amp; B")
                && sheet.contains("&lt;old&gt;")
                && sheet.contains(">=1+2</t>")
        );
        assert!(!sheet.contains("<f>"));
    }
}
