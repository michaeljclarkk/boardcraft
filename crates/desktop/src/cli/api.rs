use serde_json::{Value, json};

use super::Command;

const SCHEMA: &str = r#"
{
  __schema {
    queryType { name fields { name } }
    mutationType { name fields { name } }
    types { name kind }
  }
}"#;

const TYPE: &str = r#"
query Inspect($name: String!) {
  __type(name: $name) {
    name kind description
    fields(includeDeprecated: true) {
      name description isDeprecated deprecationReason
      args { name description defaultValue type { ...Ref } }
      type { ...Ref }
    }
    inputFields { name description defaultValue type { ...Ref } }
    enumValues(includeDeprecated: true) { name description isDeprecated deprecationReason }
    possibleTypes { name }
  }
}
fragment Ref on __Type {
  name kind ofType { name kind ofType { name kind ofType { name kind ofType { name kind } } } }
}"#;

pub(super) fn parse<'a>(args: &[&'a str]) -> Result<Command<'a>, String> {
    let invalid = "Expected schema [type], query <document> or mutation <document>. See --help.";
    let (mutation, document, options) = match args {
        ["schema"] => (false, SCHEMA, &[][..]),
        ["schema", name] if !name.is_empty() && !name.starts_with('-') => {
            return Ok(Command::Api {
                mutation: false,
                document: TYPE,
                variables: json!({"name":name}),
                operation: None,
            });
        }
        [kind @ ("query" | "mutation"), doc, rest @ ..]
            if !doc.trim().is_empty() && !doc.starts_with("--") =>
        {
            (*kind == "mutation", *doc, rest)
        }
        _ => return Err(invalid.into()),
    };
    if document.len() > 65536 {
        return Err("GraphQL documents must fit within 64 KiB.".into());
    }
    let mut variables = None;
    let mut operation = None;
    for option in options.chunks(2) {
        match option {
            ["--variables", raw] if variables.is_none() => {
                variables = Some(
                    serde_json::from_str::<Value>(raw)
                        .ok()
                        .filter(Value::is_object)
                        .ok_or("--variables must be a JSON object.")?,
                );
            }
            ["--operation", name] if operation.is_none() && !name.is_empty() => {
                operation = Some(*name)
            }
            _ => return Err(invalid.into()),
        }
    }
    Ok(Command::Api {
        mutation,
        document,
        variables: variables.unwrap_or_else(|| json!({})),
        operation,
    })
}
