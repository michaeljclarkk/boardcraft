// The raw-canonical subset of .NET 10.0.14 MailAddressParser, DotAtomReader,
// QuotedStringFormatReader and DomainLiteralReader. The caller checks NFC in
// PostgreSQL; this reader never trims, decodes escapes or changes spelling.
// https://github.com/dotnet/runtime/tree/v10.0.14/src/libraries/System.Net.Mail/src/System/Net/Mail
// This servicing version rejects all CR/LF before parsing, unlike 10.0.0.
pub(super) fn valid_address(raw: &str) -> bool {
    if raw.contains(['\r', '\n']) {
        return false;
    }
    let chars: Vec<_> = raw.chars().collect();
    let domain = if chars.last() == Some(&']') {
        let Some(start) = delimited_start(&chars, '[', false) else {
            return false;
        };
        start
    } else {
        let Some(at) = chars.iter().rposition(|ch| *ch == '@') else {
            return false;
        };
        if !dot_atom(&chars[at + 1..]) {
            return false;
        }
        at + 1
    };
    if domain < 2 || chars[domain - 1] != '@' {
        return false;
    }
    let local = &chars[..domain - 1];
    if local.last() == Some(&'"') {
        delimited_start(local, '"', true) == Some(0)
    } else {
        dot_atom(local)
    }
}

fn dot_atom(chars: &[char]) -> bool {
    !chars.is_empty()
        && chars[0] != '.'
        && !chars
            .windows(2)
            .any(|pair| pair[0] == '.' && pair[1] == '.')
        && chars.iter().copied().all(|ch| {
            !ch.is_ascii()
                || ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '.' | '!'
                        | '#'
                        | '$'
                        | '%'
                        | '&'
                        | '\''
                        | '*'
                        | '+'
                        | '-'
                        | '/'
                        | '='
                        | '?'
                        | '^'
                        | '_'
                        | '`'
                        | '{'
                        | '|'
                        | '}'
                        | '~'
                )
        })
}

fn delimited_start(chars: &[char], opening: char, unicode: bool) -> Option<usize> {
    let mut end = chars.len().checked_sub(1)?;
    while end > 0 {
        // .NET consumes FWS before testing quoted pairs. In particular a lone
        // backslash before space/tab is not an accepted escaped whitespace.
        while end > 0 && matches!(chars[end - 1], ' ' | '\t') {
            end -= 1;
        }
        let at = end.checked_sub(1)?;
        let mut before = at;
        while before > 0 && chars[before - 1] == '\\' {
            before -= 1;
        }
        if (at - before) % 2 == 1 {
            if !unicode && !chars[at].is_ascii() {
                return None;
            }
            end = before;
            continue;
        }
        let ch = chars[at];
        if ch == opening {
            return Some(at);
        }
        let allowed = if unicode {
            !ch.is_ascii() || matches!(ch as u32, 1..=9 | 11..=12 | 14..=33 | 35..=91 | 93..=127)
        } else {
            matches!(ch as u32, 1..=8 | 11..=12 | 14..=31 | 33..=90 | 94..=127)
        };
        if !allowed {
            return None;
        }
        end = at;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::valid_address;

    #[test]
    fn raw_canonical_mail_address_uses_dot_atoms_quotes_and_domain_literals() {
        for raw in [
            "Review+Tag@Example.INVALID",
            "a.@b",
            "a@b.",
            "a@!_",
            "é@例.example",
            "a\u{00a0}b@h",
            "\"\"@[]",
            "\"a b\"@[x y]",
            "\"a\\\"b\"@h",
            "\"a\\\\b\"@[a\\]b]",
            "\"a\tb\"@[a\tb]",
        ] {
            assert!(valid_address(raw), "{raw:?}");
        }
        for raw in [
            "",
            "a",
            "@b",
            "a@",
            ".a@b",
            "a@.b",
            "a..b@c",
            "a@b..c",
            " a@b",
            "a@b ",
            "a b@c",
            "a(comment)@b",
            "Name <a@b>",
            "<a@b>",
            "a@b,c@d",
            "\"a\\ b\"@h",
            "\"a\\\tb\"@h",
            "\"a\nb\"@h",
            "\"a\r\nb\"@h",
            "a@[é]",
            "a@[\\é]",
            "a@[x]tail",
            "\"a\"tail@b",
            "\"a@b",
            "a@[b",
            "a\0@b",
        ] {
            assert!(!valid_address(raw), "{raw:?}");
        }
        // NFC is deliberately a separate store check, not a lossy rewrite here.
        assert!(valid_address("e\u{0301}@example.invalid"));
    }
}
