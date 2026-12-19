use super::*;
pub(super) struct Upload {
    pub name: String,
    pub content: Vec<u8>,
    pub tag: String,
}
type Request = GraphQLRequest<DefaultScalarValue>;
pub(super) fn read(req: &mut dyn WireRequest) -> Result<(Request, Option<Upload>), u16> {
    let media = crate::web_session::one(req, "Content-Type")?
        .unwrap_or_default()
        .to_owned();
    let mut parts = media.split(';').map(str::trim);
    match parts.next() {
        Some("application/json") => Ok((crate::read_json_limit(req, 1024 * 1024)?, None)),
        Some("multipart/form-data") => {
            let boundary = parts
                .find_map(|s| s.strip_prefix("boundary="))
                .ok_or(400u16)?
                .trim_matches('"');
            if boundary.is_empty() || boundary.len() > 70 || boundary.contains(['\r', '\n']) {
                return Err(400);
            }
            let body = crate::read_body(req, 11 * 1024 * 1024)?;
            let (request, file) = parse(&body, boundary).ok_or(400u16)?;
            Ok((request, Some(file)))
        }
        _ => Err(415),
    }
}
fn split<'a>(bytes: &'a [u8], token: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
    let pos = bytes.windows(token.len()).position(|b| b == token)?;
    Some((&bytes[..pos], &bytes[pos + token.len()..]))
}
fn parse(bytes: &[u8], boundary: &str) -> Option<(Request, Upload)> {
    let separator = format!("\r\n--{boundary}");
    let mut input = bytes.strip_prefix(&separator.as_bytes()[2..])?;
    let mut fields = std::collections::HashMap::new();
    let mut upload = None;
    while !matches!(input, b"--" | b"--\r\n") {
        let (headers, rest) = split(input.strip_prefix(b"\r\n")?, b"\r\n\r\n")?;
        if headers.len() > 8192 {
            return None;
        }
        let disposition = std::str::from_utf8(headers).ok()?.lines().find_map(|s| {
            let (k, v) = s.split_once(':')?;
            k.eq_ignore_ascii_case("Content-Disposition")
                .then_some(v.trim())
        })?;
        let param = |key: &str| {
            disposition
                .split(';')
                .skip(1)
                .filter_map(|s| s.trim().split_once('='))
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.trim_matches('"'))
        };
        let name = param("name")?;
        let (value, next) = split(rest, separator.as_bytes())?;
        input = next;
        if let Some(filename) = param("filename") {
            if upload.is_some()
                || filename.is_empty()
                || value.is_empty()
                || value.len() > 10 * 1024 * 1024
            {
                return None;
            }
            upload = Some((
                name,
                Upload {
                    name: filename.to_owned(),
                    content: value.to_vec(),
                    tag: Uuid::new_v4().to_string(),
                },
            ));
        } else if !matches!(name, "map" | "query" | "operations")
            || value.len() > 1024 * 1024
            || fields
                .insert(name, std::str::from_utf8(value).ok()?)
                .is_some()
        {
            return None;
        }
    }
    let (key, file) = upload?;
    let map: Value = serde_json::from_str(fields.remove("map")?).ok()?;
    if map.as_object()?.len() != 1 || fields.len() != 1 {
        return None;
    }
    let mut request: Value = if let Some(raw) = fields.get("operations") {
        if map.get(key)? != &json!(["variables.file"]) {
            return None;
        }
        serde_json::from_str(raw).ok()?
    } else {
        let query = fields.get("query")?;
        if query.len() > 100000 || map.get(key)?.as_str()? != "variables.file" {
            return None;
        }
        json!({"query":query,"variables":{"file":null}})
    };
    let slot = request.pointer_mut("/variables/file")?;
    if !slot.is_null() {
        return None;
    }
    *slot = json!(file.tag);
    Some((serde_json::from_value(request).ok()?, file))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_mapped_binary_file() {
        let body = b"--x\r\nContent-Disposition: form-data; name=\"query\"\r\n\r\nmutation($file: File!) { add_file_to_update(update_id:\"1\",file:$file){id} }\r\n--x\r\nContent-Disposition: form-data; name=\"map\"\r\n\r\n{\"0\":\"variables.file\"}\r\n--x\r\nContent-Disposition: form-data; name=\"0\"; filename=\"a.bin\"\r\n\r\n\0\xff\r\n--x--\r\n";
        let (request, file) = parse(body, "x").unwrap();
        assert!(request.query.contains("add_file_to_update"));
        assert_eq!(file.content, b"\0\xff");
        assert!(parse(&body[..body.len() - 4], "x").is_none());
    }
}
