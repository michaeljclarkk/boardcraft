//! Bounded JSON presentation. Accepted tokens remain ordered and numbers never
//! pass through a floating-point or object-value representation.
use serde::{Deserialize, de::IgnoredAny};

const MAX_DEPTH: usize = 128;
const MAX_RENDERED: usize = 2 * 1024 * 1024;
// Per-BMP-scalar WillEncode results from the application Android runtime's
// System.Text.Encodings.Web10.0.16 UnsafeRelaxedJsonEscaping encoder. Its global
// blocklist includes unassigned/private-use scalars and non-ASCII separators.
// Supplementary scalars are always written as uppercase UTF-16 escape pairs.
const NATIVE_ESCAPES: &[u8; 8192] = include_bytes!("native-json-escapes.bin");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JsonError {
    Invalid,
    Depth,
    Limit,
    DecodedLimit,
}

pub(super) fn format(text: &str, decode_strings: bool) -> Result<String, JsonError> {
    present(text, decode_strings, 0)
}

fn present(text: &str, decode_strings: bool, string_depth: usize) -> Result<String, JsonError> {
    // Native UTF-8 decoding has already removed its one permitted BOM. The
    // desktop JSON presentation additionally strips one at this stage.
    let source = if decode_strings {
        text.strip_prefix('\u{feff}').unwrap_or(text)
    } else {
        text
    };
    check_depth(source)?;
    // IgnoredAny validates the grammar without rounding a number or collecting
    // object properties. Its iterative parser is bounded by check_depth above.
    let mut validator = serde_json::Deserializer::from_str(source);
    IgnoredAny::deserialize(&mut validator).map_err(|_| JsonError::Invalid)?;
    validator.end().map_err(|_| JsonError::Invalid)?;

    let bytes = source.as_bytes();
    let mut output = Limited::new(JsonError::Limit);
    let mut index = 0;
    let mut depth = 0;
    let mut previous = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        match byte {
            b'"' => {
                let end = string_end(bytes, index)?;
                let token = &source[index..end];
                if decode_strings {
                    // The application desktop app keeps key escapes, then decodes value
                    // strings as a separate, explicitly readable presentation.
                    output.push(token)?;
                } else {
                    // The native JsonDocument writer normalizes string escapes
                    // while retaining each original numeric token/property.
                    let decoded: String =
                        serde_json::from_str(token).map_err(|_| JsonError::Invalid)?;
                    native_string(&decoded, &mut output)?;
                }
                index = end;
                previous = b'"';
                continue;
            }
            b'{' | b'[' => {
                output.push(&source[index..index + 1])?;
                depth += 1;
                let next = bytes[index + 1..]
                    .iter()
                    .copied()
                    .find(|byte| !byte.is_ascii_whitespace());
                if !matches!(next, Some(b'}' | b']')) {
                    output.newline(depth)?;
                }
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1).ok_or(JsonError::Invalid)?;
                if !matches!(previous, b'{' | b'[') {
                    output.newline(depth)?;
                }
                output.push(&source[index..index + 1])?;
            }
            b',' => {
                output.push(",")?;
                output.newline(depth)?;
            }
            b':' => output.push(": ")?,
            _ => {
                let start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && !matches!(bytes[index], b',' | b']' | b'}')
                {
                    index += 1;
                }
                output.push(&source[start..index])?;
                previous = bytes[index - 1];
                continue;
            }
        }
        previous = byte;
        index += 1;
    }
    let formatted = output.text;
    if !decode_strings || string_depth >= 8 {
        return Ok(formatted);
    }
    decode_values(&formatted, string_depth)
}

fn native_string(value: &str, output: &mut Limited) -> Result<(), JsonError> {
    output.push("\"")?;
    for ch in value.chars() {
        match ch {
            '"' => output.push("\\\"")?,
            '\\' => output.push("\\\\")?,
            '\u{8}' => output.push("\\b")?,
            '\u{c}' => output.push("\\f")?,
            '\n' => output.push("\\n")?,
            '\r' => output.push("\\r")?,
            '\t' => output.push("\\t")?,
            _ if ch as u32 > 0xffff
                || NATIVE_ESCAPES[ch as usize / 8] & (1 << (ch as usize % 8)) != 0 =>
            {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    output.push(&format!("\\u{unit:04X}"))?;
                }
            }
            _ => output.push(ch.encode_utf8(&mut [0; 4]))?,
        }
    }
    output.push("\"")
}

fn check_depth(source: &str) -> Result<(), JsonError> {
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut escaped = false;
    for byte in source.bytes() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else if byte == b'"' {
            quoted = true;
        } else if matches!(byte, b'{' | b'[') {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(JsonError::Depth);
            }
        } else if matches!(byte, b'}' | b']') {
            depth = depth.saturating_sub(1);
        }
    }
    Ok(())
}

fn string_end(bytes: &[u8], start: usize) -> Result<usize, JsonError> {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Ok(index + 1),
            b'\\' => index += 2,
            _ => index += 1,
        }
    }
    Err(JsonError::Invalid)
}

fn decode_values(source: &str, string_depth: usize) -> Result<String, JsonError> {
    let mut output = Limited::new(JsonError::DecodedLimit);
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut start = 0;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let end = string_end(bytes, index)?;
        if bytes.get(end) == Some(&b':') {
            index = end;
            continue;
        }
        let mut value: String =
            serde_json::from_str(&source[index..end]).map_err(|_| JsonError::Invalid)?;
        if value
            .trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
            .starts_with(['{', '['])
        {
            if let Ok(nested) = present(&value, true, string_depth + 1) {
                value = nested;
            }
        }
        let line_start = source[..index]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        let indent = source[line_start..index]
            .bytes()
            .take_while(|byte| *byte == b' ')
            .count();
        output.push(&source[start..index])?;
        output.push("\"")?;
        let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
        for (line, part) in normalized.split('\n').enumerate() {
            if line != 0 {
                output.newline(indent / 2)?;
            }
            output.push(part)?;
        }
        output.push("\"")?;
        index = end;
        start = end;
    }
    output.push(&source[start..])?;
    Ok(output.text)
}

struct Limited {
    text: String,
    utf16: usize,
    error: JsonError,
}

impl Limited {
    fn new(error: JsonError) -> Self {
        Self {
            text: String::new(),
            utf16: 0,
            error,
        }
    }

    fn push(&mut self, value: &str) -> Result<(), JsonError> {
        let utf16 = value.encode_utf16().count();
        if self.text.len().saturating_add(value.len()) > MAX_RENDERED
            || self.utf16.saturating_add(utf16) > MAX_RENDERED
        {
            return Err(self.error);
        }
        self.text.push_str(value);
        self.utf16 += utf16;
        Ok(())
    }

    fn newline(&mut self, depth: usize) -> Result<(), JsonError> {
        self.push("\n")?;
        for _ in 0..depth {
            self.push("  ")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_source_numbers_duplicate_keys_and_string_boundaries() {
        let source = r#"{"id":900719925474099312345,"n":1.2300,"zero":-0,"exp":1e+09,"dup":1,"dup":2,"text":"literal { } [ ] \"quote\" \\ line\nnext","empty":[]}"#;
        let result = format(source, false).unwrap();
        for token in [
            "900719925474099312345",
            "1.2300",
            "-0",
            "1e+09",
            "\"dup\": 1",
            "\"dup\": 2",
            r#"\"quote\""#,
            r#"\nnext"#,
            "[]",
        ] {
            assert!(result.contains(token), "{token}: {result}");
        }
        assert!(format("1e9999", false).is_ok());
        assert_eq!(format(r#"{"a":1,}"#, false), Err(JsonError::Invalid));
        assert_eq!(format("{} trailing", false), Err(JsonError::Invalid));
        assert_eq!(format("\u{feff}{}", false), Err(JsonError::Invalid));
        assert_eq!(format("\u{feff}{}", true).unwrap(), "{}");
    }

    #[test]
    fn native_normalizes_strings_while_desktop_decodes_only_value_strings() {
        let source = r#"{"\u006bey":"line\r\nnext","nested":"{\"id\":900719925474099312345,\"dup\":1,\"dup\":2}","literal":"[invalid]"}"#;
        let native = format(source, false).unwrap();
        assert!(native.contains(r#""key": "line\r\nnext""#));
        assert!(native.contains(r#""nested": "{\"id\":"#));
        let desktop = format(source, true).unwrap();
        assert!(desktop.contains("\"\\u006bey\": \"line\n  next\""));
        assert!(desktop.contains("\"nested\": \"{\n    \"id\": 900719925474099312345,"));
        assert!(desktop.contains("\"dup\": 1"));
        assert!(desktop.contains("\"dup\": 2"));
        assert!(desktop.contains("\"literal\": \"[invalid]\""));
    }

    #[test]
    fn native_uses_the_expected_unicode_escapes_for_keys_and_values() {
        let source = "{\"🙂\":\"é<>&+\u{a0}\u{2028}\u{2029}\u{200b}\u{e000}\u{378}\\u000b\\u007f\",\"emoji\":\"\\ud83d\\ude42\"}";
        let native = format(source, false).unwrap();
        assert!(native.contains(r#""\uD83D\uDE42": "é<>&+\u00A0\u2028\u2029"#));
        assert!(native.contains("\u{200b}\\uE000\\u0378\\u000B\\u007F"));
        assert!(native.contains(r#""emoji": "\uD83D\uDE42""#));
        assert!(format(source, true).unwrap().contains("\"emoji\": \"🙂\""));

        let maximum = (MAX_RENDERED - 2) / 12;
        let accepted = serde_json::to_string(&"🙂".repeat(maximum)).unwrap();
        assert!(format(&accepted, false).is_ok());
        let too_long = serde_json::to_string(&"🙂".repeat(maximum + 1)).unwrap();
        assert_eq!(format(&too_long, false), Err(JsonError::Limit));
    }

    #[test]
    fn admits_exact_depth_and_bounds_expansion_before_retaining_output() {
        let at_limit = format!("{}0{}", "[".repeat(128), "]".repeat(128));
        assert!(format(&at_limit, false).is_ok());
        assert_eq!(
            format(&format!("[{at_limit}]"), false),
            Err(JsonError::Depth)
        );
        let expanded = format!(
            "{}{}{}",
            "[".repeat(127),
            vec!["0"; 12_000].join(","),
            "]".repeat(127)
        );
        assert_eq!(format(&expanded, false), Err(JsonError::Limit));
    }
}
