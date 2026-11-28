//! Streaming client for OpenAI-compatible `/chat/completions` endpoints,
//! used for Gemini, Groq, OpenRouter, Ollama and custom services.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::stream::{Outcome, StreamEvent};

pub struct Request {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub system: String,
    pub user: String,
    /// OpenRouter's `reasoning.effort`: how long a reasoning model may think
    /// before answering. `None` sends no reasoning setting at all.
    pub reasoning_effort: Option<&'static str>,
    /// Upper limit on generated tokens; `None` leaves the provider default.
    pub max_tokens: Option<u32>,
}

/// Runs a streaming request, forwarding events to `tx` until the stream
/// ends, an error occurs, or `cancel` is set. Blocking: call from a thread.
pub fn stream_explanation(
    req: Request,
    tx: Sender<StreamEvent>,
    cancel: Arc<AtomicBool>,
    repaint: impl Fn(),
) {
    let send = |ev: StreamEvent| {
        let _ = tx.send(ev);
        repaint();
    };
    match run(req, &send, &cancel) {
        Ok(outcome) => send(StreamEvent::Done(outcome)),
        Err(e) => send(StreamEvent::Error(e)),
    }
}

fn run(req: Request, send: &dyn Fn(StreamEvent), cancel: &AtomicBool) -> Result<Outcome, String> {
    let base = req.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Set a base URL for this provider in Settings.".into());
    }
    if req.model.trim().is_empty() {
        return Err("Set a model name in Settings.".into());
    }
    let url = format!("{base}/chat/completions");

    let mut body = json!({
        "model": req.model.trim(),
        "stream": true,
        "messages": [
            { "role": "system", "content": req.system },
            { "role": "user", "content": req.user },
        ],
    });
    if let Some(effort) = req.reasoning_effort {
        body["reasoning"] = json!({ "effort": effort });
    }
    if let Some(n) = req.max_tokens {
        body["max_tokens"] = json!(n);
    }

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // Local models and long explanations can stream for many minutes.
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;

    let post = |body: &Value| {
        let mut builder = client
            .post(&url)
            .header("content-type", "application/json")
            .body(body.to_string());
        if let Some(key) = &req.api_key {
            builder = builder.bearer_auth(key);
        }
        builder.send().map_err(|e| {
            if e.is_connect() && (base.contains("localhost") || base.contains("127.0.0.1")) {
                format!(
                    "Couldn't connect to {base}. Is Ollama running? Start it with `ollama serve`."
                )
            } else {
                format!("Network error: {e}")
            }
        })
    };

    let mut resp = post(&body)?;
    // Some models refuse the optional speed settings; ask once more without
    // the ones the error message names.
    let optional = [("reasoning", "reasoning"), ("max_tokens", "max_tokens")];
    if resp.status().as_u16() == 400 && optional.iter().any(|(k, _)| body.get(*k).is_some()) {
        let text = resp.text().unwrap_or_default();
        let lower = text.to_lowercase();
        let named: Vec<&str> = optional
            .iter()
            .filter(|(k, word)| body.get(*k).is_some() && lower.contains(word))
            .map(|(k, _)| *k)
            .collect();
        if named.is_empty() {
            return Err(describe_http_error(400, &text, &req.model));
        }
        if let Some(obj) = body.as_object_mut() {
            for k in named {
                obj.remove(k);
            }
        }
        resp = post(&body)?;
    }
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().unwrap_or_default();
        return Err(describe_http_error(status.as_u16(), &text, &req.model));
    }

    let reader = BufReader::new(resp);
    let mut finish_reason: Option<String> = None;
    let mut output_tokens: Option<u64> = None;
    let mut model_sent = false;

    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let line = line.map_err(|e| format!("Stream interrupted: {e}"))?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(ev) = serde_json::from_str::<Value>(data) else {
            continue;
        };

        if let Some(msg) = error_message(&ev) {
            return Err(format!("API error: {msg}"));
        }
        if !model_sent {
            if let Some(m) = ev["model"].as_str().filter(|m| !m.is_empty()) {
                send(StreamEvent::Model(m.to_owned()));
                model_sent = true;
            }
        }
        if let Some(n) = ev["usage"]["completion_tokens"].as_u64() {
            output_tokens = Some(n);
        }

        let choice = &ev["choices"][0];
        let delta = &choice["delta"];
        let reasoning = reasoning_text(delta);
        if !reasoning.is_empty() {
            send(StreamEvent::Thinking(reasoning));
        }
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            send(StreamEvent::Text(t.to_owned()));
        }
        if let Some(r) = choice["finish_reason"].as_str() {
            finish_reason = Some(r.to_owned());
        }
    }

    Ok(match finish_reason.as_deref() {
        Some("stop") | Some("end_turn") | None => Outcome::Complete { output_tokens },
        Some("length") => Outcome::Truncated,
        Some("content_filter") => Outcome::Refused { category: None },
        Some(other) => Outcome::Other(other.to_owned()),
    })
}

/// Reasoning text from a streamed delta. Providers use `reasoning_content`
/// (DeepSeek, Groq), `reasoning` (OpenRouter, Ollama) or OpenRouter's
/// structured `reasoning_details`; only the first one present is used, since
/// OpenRouter can send the same text in two of them.
fn reasoning_text(delta: &Value) -> String {
    if let Some(t) = delta["reasoning_content"]
        .as_str()
        .or_else(|| delta["reasoning"].as_str())
    {
        return t.to_owned();
    }
    delta["reasoning_details"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|d| d["text"].as_str().or_else(|| d["summary"].as_str()))
                .collect()
        })
        .unwrap_or_default()
}

/// Errors come as `{"error": {...}}`, `[{"error": {...}}]` (Gemini), or
/// `{"error": "text"}` (Ollama).
fn error_message(v: &Value) -> Option<String> {
    let err = if v.is_array() {
        &v[0]["error"]
    } else {
        &v["error"]
    };
    if let Some(s) = err.as_str() {
        return Some(s.to_owned());
    }
    err["message"].as_str().map(str::to_owned)
}

fn describe_http_error(status: u16, body: &str, model: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| error_message(&v))
        .unwrap_or_else(|| body.chars().take(500).collect());
    let lower = detail.to_lowercase();
    let hint = match status {
        400 | 403 if lower.contains("location") || lower.contains("region") => {
            " This service isn't available in your country; choose another provider \
             in Settings (OpenRouter or Ollama)."
                .to_owned()
        }
        400 if lower.contains("api key") || lower.contains("api_key") => {
            " Check the API key in Settings.".to_owned()
        }
        400 | 404 if lower.contains("model") => {
            format!(" The model \"{model}\" may not exist here; check the name in Settings.")
        }
        401 | 403 => " Check the API key in Settings.".to_owned(),
        404 => " Check the base URL and model name in Settings.".to_owned(),
        413 => " The code is too large for one request.".to_owned(),
        429 => " Rate limited or free quota used up; wait a bit and try again.".to_owned(),
        500..=599 => " The service is having trouble; try again shortly.".to_owned(),
        _ => String::new(),
    };
    format!("HTTP {status}: {detail}{hint}")
}

/// The free models OpenRouter offers right now (no key needed), automatic
/// router first, then by name.
pub fn openrouter_free_models() -> Result<Vec<String>, String> {
    let text = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?
        .get("https://openrouter.ai/api/v1/models")
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| format!("Couldn't load the model list: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str())
        .filter(|id| id.ends_with(":free") || *id == "openrouter/free")
        .map(str::to_owned)
        .collect();
    ids.sort_by_key(|id| (id != "openrouter/free", id.clone()));
    Ok(ids)
}
