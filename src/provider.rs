use serde_json::json;
use std::time::Duration;

pub fn complete(endpoint: &str, model: &str, key: &str, prompt: &str) -> Result<String, String> {
    complete_bounded(endpoint, model, key, prompt, 2048)
}

pub fn complete_bounded(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
) -> Result<String, String> {
    complete_with_usage(endpoint, model, key, prompt, max_tokens).map(|result| result.0)
}

pub fn complete_with_usage(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
) -> Result<(String, Option<Usage>), String> {
    complete_with_tuning(
        endpoint,
        model,
        key,
        prompt,
        max_tokens,
        &Default::default(),
    )
}

pub fn complete_with_tuning(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
    tuning: &crate::model::ModelTuning,
) -> Result<(String, Option<Usage>), String> {
    complete_with_default_off(endpoint, model, key, prompt, max_tokens, tuning, false)
}

/// 優先抽查重讀用，回傳輸出上限、參數與等待秒數。
/// 本機 Strata 的 Qwen 沒指定思考時先低度推理，其他服務照原設定。
fn reread_plan(
    endpoint: &str,
    model: &str,
    max_tokens: u32,
    tuning: &crate::model::ModelTuning,
) -> (u32, crate::model::ModelTuning, u64) {
    let mut tuning = tuning.clone();
    let local = reqwest::Url::parse(endpoint).is_ok_and(|url| strata_qwen(&url, model));
    if !local || tuning.thinking.is_some() {
        return (max_tokens, tuning, 90);
    }
    tuning.thinking = Some(true);
    tuning.effort = Some("low".into());
    // 推理也算輸出，一批常要一分多鐘，沿用一般上限會中途被切斷。
    (max_tokens.max(12_000), tuning, 300)
}

pub fn complete_reread(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
    tuning: &crate::model::ModelTuning,
) -> Result<(String, Option<Usage>), String> {
    let (limit, tuning, timeout) = reread_plan(endpoint, model, max_tokens, tuning);
    request(endpoint, model, key, prompt, limit, &tuning, false, timeout)
}

pub(crate) fn complete_with_default_off(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
    tuning: &crate::model::ModelTuning,
    default_off: bool,
) -> Result<(String, Option<Usage>), String> {
    request(
        endpoint,
        model,
        key,
        prompt,
        max_tokens,
        tuning,
        default_off,
        90,
    )
}

#[allow(clippy::too_many_arguments)]
fn request(
    endpoint: &str,
    model: &str,
    key: &str,
    prompt: &str,
    max_tokens: u32,
    tuning: &crate::model::ModelTuning,
    default_off: bool,
    timeout: u64,
) -> Result<(String, Option<Usage>), String> {
    tuning.validate()?;
    if max_tokens == 0 {
        return Err("Token limit must be positive".into());
    }
    let url = reqwest::Url::parse(endpoint).map_err(|_| "Invalid endpoint")?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("Endpoint must use HTTPS".into());
    }
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout))
        .build()
        .map_err(|_| "Unable to initialize HTTP client")?;
    let mut payload = json!({"model": model, "max_tokens": max_tokens, "messages": [{"role": "user", "content": prompt}]});
    for (name, value) in [
        ("temperature", tuning.temperature),
        ("top_p", tuning.top_p),
        ("presence_penalty", tuning.presence_penalty),
        ("frequency_penalty", tuning.frequency_penalty),
    ] {
        if let Some(value) = value {
            payload[name] = json!(value);
        }
    }
    if let Some(thinking) = tuning
        .thinking
        .or_else(|| (default_off || strata_qwen(&url, model)).then_some(false))
    {
        payload["chat_template_kwargs"] = json!({"enable_thinking": thinking});
    }
    if tuning.thinking == Some(false) {
        payload["reasoning_effort"] = json!("none");
    } else if let Some(effort) = &tuning.effort {
        payload["reasoning_effort"] = json!(effort);
    }
    let mut request = client.post(endpoint);
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    let response = request
        .json(&payload)
        .send()
        .map_err(|_| "Request failed")?;
    if !response.status().is_success() {
        return Err(format!("Provider returned HTTP {}", response.status()));
    }
    let body: serde_json::Value = response.json().map_err(|_| "Invalid provider response")?;
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or("Missing provider response")?;
    let usage = body.get("usage").and_then(|usage| {
        Some(Usage {
            prompt_tokens: usage.get("prompt_tokens")?.as_u64()?,
            completion_tokens: usage.get("completion_tokens")?.as_u64()?,
        })
    });
    Ok((content, usage))
}

fn strata_qwen(url: &reqwest::Url, model: &str) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        && url.port_or_known_default() == Some(8080)
        && model.to_ascii_lowercase().starts_with("qwen")
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

// Walk every nested value so duplicate object keys cannot be silently discarded.
struct UniqueJson;

impl<'de> serde::Deserialize<'de> for UniqueJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueJson;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("JSON with unique object keys")
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                while seq.next_element::<UniqueJson>()?.is_some() {}
                Ok(UniqueJson)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut keys = std::collections::HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !keys.insert(key) {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                    map.next_value::<UniqueJson>()?;
                }
                Ok(UniqueJson)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// Accept a single Markdown JSON fence while leaving JSON validation to the caller.
pub fn json_content(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("```") {
        if let Some((language, body)) = rest.split_once('\n') {
            if (language.trim().is_empty() || language.trim().eq_ignore_ascii_case("json"))
                && body.trim_end().ends_with("```")
            {
                return body.trim_end().strip_suffix("```").unwrap_or(body).trim();
            }
        }
    }
    if let Some(inner) = raw.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        let inner = inner.trim();
        if inner.starts_with('{') && serde_json::from_str::<UniqueJson>(inner).is_ok() {
            return inner;
        }
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::{json_content, strata_qwen};

    #[test]
    fn reread_thinks_a_little_only_on_local_qwen() {
        use super::reread_plan;
        use crate::model::ModelTuning;
        let zero = ModelTuning {
            temperature: Some(0.0),
            ..Default::default()
        };
        let strata = "http://127.0.0.1:8080/v1/chat/completions";
        let (limit, tuning, timeout) = reread_plan(strata, "qwen4", 4096, &zero);
        assert_eq!((limit, timeout), (12_000, 300));
        assert_eq!(tuning.temperature, Some(0.0));
        assert_eq!(tuning.thinking, Some(true));
        assert_eq!(tuning.effort.as_deref(), Some("low"));
        assert!(tuning.validate().is_ok());
        // 使用者自己關掉思考，或用其他服務，都不改。
        let off = ModelTuning {
            thinking: Some(false),
            ..zero.clone()
        };
        for (endpoint, model, tuning) in [
            (strata, "qwen4", &off),
            (strata, "other", &zero),
            ("https://example.com/v1/chat/completions", "qwen4", &zero),
        ] {
            assert_eq!(
                reread_plan(endpoint, model, 4096, tuning),
                (4096, tuning.clone(), 90)
            );
        }
    }

    #[test]
    fn thinking_option_is_limited_to_local_qwen() {
        let url = |s| reqwest::Url::parse(s).unwrap();
        assert!(strata_qwen(&url("http://127.0.0.1:8080/v1"), "Qwen4"));
        assert!(!strata_qwen(&url("http://127.0.0.1:8081/v1"), "Qwen4"));
        assert!(!strata_qwen(&url("http://127.0.0.1:8080/v1"), "other"));
        assert!(!strata_qwen(&url("https://example.com:8080/v1"), "qwen4"));
    }

    #[test]
    fn unwraps_single_backtick_only_for_unique_complete_objects() {
        assert_eq!(json_content("` {\"123\":\"A\"} `"), "{\"123\":\"A\"}");
        assert_eq!(json_content("`{\"x\":\"a`b\"}`"), "{\"x\":\"a`b\"}");
        for bad in [
            "`{\"a\":1,\"a\":2}`",
            r#"`{"a":1,"\u0061":2}`"#,
            "`{\"nested\":{\"a\":1,\"a\":2}}`",
            "`{\"a\":[{\"b\":1,\"b\":2}]} `",
            "`[1,2]`",
            "`{} extra`",
            "``{}``",
            "`{bad}`",
            "prefix `{}`",
        ] {
            assert_eq!(json_content(bad), bad);
        }
        assert_eq!(json_content("{\"a\":1}"), "{\"a\":1}");
    }

    #[test]
    fn unwraps_only_complete_fences() {
        assert_eq!(json_content("```json\n{}\n```"), "{}");
        assert_eq!(json_content("```json\n{}"), "```json\n{}");
        assert_eq!(json_content("```JSON\r\n{}\r\n```"), "{}");
        assert_eq!(json_content("```text\n{}\n```"), "```text\n{}\n```");
    }
}
