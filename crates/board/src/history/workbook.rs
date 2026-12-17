use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

/// Activity values are always text, including strings that look like spreadsheet formulas.
pub fn workbook<'a>(rows: impl Iterator<Item = [&'a str; 8]>) -> std::io::Result<Vec<u8>> {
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
    write_sheets(
        std::iter::once(("Activity log", std::iter::once(headers).chain(rows))),
        true,
    )
}

/// Write one worksheet per board, keeping all user content in inline text cells.
pub fn search_workbook(sheets: &[(String, Vec<Vec<String>>)]) -> std::io::Result<Vec<u8>> {
    write_sheets(
        sheets
            .iter()
            .map(|(name, rows)| (name.as_str(), rows.iter())),
        false,
    )
}

fn write_sheets<'a, R: IntoIterator>(
    sheets: impl Iterator<Item = (&'a str, R)>,
    activity: bool,
) -> std::io::Result<Vec<u8>>
where
    R::Item: IntoIterator,
    <R::Item as IntoIterator>::Item: AsRef<str>,
{
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut types = String::from(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    );
    let mut book = String::from(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    let mut rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (index, (name, rows)) in sheets.enumerate() {
        let n = index + 1;
        let name = name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        types.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        book.push_str(&format!(
            r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#
        ));
        rels.push_str(&format!(r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#));
        zip.start_file(format!("xl/worksheets/sheet{n}.xml"), options)?;
        zip.write_all(br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#)?;
        for (index, row) in rows.into_iter().enumerate() {
            write!(zip, "<row r=\"{}\">", index + 1)?;
            let mut first = true;
            for value in row {
                let value = value.as_ref();
                let mut text = String::new();
                let utc;
                let value = if activity
                    && first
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
                first = false;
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
                    r#"<c t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c>"#
                )?;
            }
            zip.write_all(b"</row>")?;
        }
        zip.write_all(b"</sheetData></worksheet>")?;
    }
    for (name,xml) in [
        ("[Content_Types].xml",types+"</Types>"),
        ("xl/workbook.xml",book+"</sheets></workbook>"),
        ("xl/_rels/workbook.xml.rels",rels+"</Relationships>"),
        ("_rels/.rels",r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_owned()),
    ] {zip.start_file(name,options)?;zip.write_all(xml.as_bytes())?;}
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
