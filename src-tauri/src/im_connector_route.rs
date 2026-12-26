use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::Value;

pub(crate) fn token(id: &str) -> String {
    format!("c_{}", URL_SAFE_NO_PAD.encode(id))
}

/// Only an exact final option in the inbound text can select a connector.
pub(crate) fn split_selector(input: &str) -> Result<(&str, Option<&str>), String> {
    let input = input.trim();
    let Some((offset, _)) = input.match_indices("--connector").find(|(offset, value)| {
        let before = input[..*offset].chars().next_back();
        let after = input[*offset + value.len()..].chars().next();
        before.is_none_or(char::is_whitespace)
            && after.is_none_or(|c| c.is_whitespace() || matches!(c, '=' | ':' | '：'))
    }) else {
        return Ok((input, None));
    };
    let mut fields = input[offset..].split_whitespace();
    let option = fields.next();
    let selector = fields.next();
    if let Some(selector) = selector.filter(|value| valid_token(value)) {
        if option == Some("--connector") && fields.next().is_none() {
            return Ok((input[..offset].trim_end(), Some(selector)));
        }
    }
    Err("请在消息末尾填写一次 --connector <连接器标识>。".into())
}

fn valid_token(value: &str) -> bool {
    let Some(encoded) = value.strip_prefix("c_") else {
        return false;
    };
    if encoded.is_empty() || encoded.len() > 214 {
        return false;
    }
    URL_SAFE_NO_PAD.decode(encoded).ok().is_some_and(|bytes| {
        !bytes.is_empty()
            && bytes.len() <= 160
            && std::str::from_utf8(&bytes).is_ok_and(|id| !id.chars().any(char::is_control))
    })
}

pub(crate) fn enabled(connector: &Value) -> bool {
    connector["enabled"] != false && connector["config"]["enabled"] != false
}

/// Include disabled bindings when deciding whether a choice is unambiguous.
pub(crate) fn bound<'a>(workspace: &'a Value, profile: &Value, kind: &str) -> Vec<&'a Value> {
    profile["connectorIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| {
            workspace["connectors"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|connector| connector["id"] == *id && connector["kind"] == kind)
        })
        .collect()
}

pub(crate) fn label(connector: &Value) -> String {
    let name = connector["name"].as_str().unwrap_or_default().trim();
    let config = &connector["config"];
    let contains_config_value = [
        "addr",
        "evidenceUrl",
        "uploadAddr",
        "header",
        "uploadHeader",
        "reportHeader",
    ]
    .into_iter()
    .filter_map(|field| config[field].as_str())
    .any(|value| !value.trim().is_empty() && name.contains(value.trim()));
    if name.is_empty() || contains_config_value || name.contains("://") {
        return "连接器".into();
    }
    let text = crate::wecom_sanitize::redact_credentials(name);
    let text: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    if text.is_empty() {
        "连接器".into()
    } else {
        text
    }
}

pub(crate) fn choices<'a>(connectors: impl IntoIterator<Item = &'a Value>) -> String {
    connectors
        .into_iter()
        .filter_map(|connector| {
            let id = connector["id"].as_str()?;
            let state = if enabled(connector) {
                ""
            } else {
                "（已停用）"
            };
            Some(format!(
                "{}{state} · --connector {}",
                label(connector),
                token(id)
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selects_only_canonical_tokens_at_the_end_of_the_message() {
        let selector = token("测试/legacy:a");
        let input = format!("生产日志　--connector {selector}\n");
        assert_eq!(
            split_selector(&input),
            Ok(("生产日志", Some(selector.as_str())))
        );
        assert_eq!(
            split_selector("https://example.invalid/--connector"),
            Ok(("https://example.invalid/--connector", None))
        );
        for input in [
            "生产日志 --connector",
            "生产日志 --connector=c_YQ",
            "生产日志 --connector：c_YQ",
            "生产日志 --connector c_YR",
            "生产日志 --connector c_YQ --connector c_Yg",
            "生产日志 --connector c_YQ 其他字",
        ] {
            assert!(split_selector(input).is_err(), "{input}");
        }
    }

    #[test]
    fn preserves_binding_order_and_includes_disabled_bindings() {
        let workspace = json!({"connectors":[{"id":"a","kind":"skywalking","name":"测试 A"},
            {"id":"b","kind":"skywalking","name":"测试 B","config":{"enabled":false}},
            {"id":"c","kind":"skywalking"}]});
        let profile = json!({"connectorIds":["b","a"]});
        let selected = bound(&workspace, &profile, "skywalking");
        assert_eq!(selected.len(), 2);
        assert!(!enabled(selected[0]));
        assert!(choices(selected.iter().copied()).contains("测试 B（已停用）"));
        assert_eq!(
            choices(selected.into_iter().filter(|c| enabled(c))),
            "测试 A · --connector c_YQ"
        );
    }

    #[test]
    fn choices_suppress_endpoints_and_credentials_pasted_as_names() {
        let connector = json!({"id":"a","name":"生产 https://internal.invalid/path"});
        assert_eq!(choices([&connector]), "连接器 · --connector c_YQ");
        let connector =
            json!({"id":"b","name":"生产 fixture-secret","config":{"header":"fixture-secret"}});
        assert_eq!(choices([&connector]), "连接器 · --connector c_Yg");
    }
}
