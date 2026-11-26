//! Minimal streaming client for the Claude Messages API over raw HTTP.
//!
//! There is no official Anthropic SDK for Rust, so this talks to
//! `POST /v1/messages` directly and parses the Server-Sent Events stream.

use std::io::{BufRead, BufReader};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::stream::{Outcome, StreamEvent};

const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2026-10-21";
/// Server-side refusal fallback: if a safety classifier declines, the API
/// retries on a fallback model within the same stream.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const MAX_TOKENS: u32 = 64_000;

/// How the request authenticates.
#[derive(Clone)]
pub enum Credential {
    ApiKey(String),
    /// Short-lived OAuth access token from `ant auth login`.
    Bearer(String),
}

/// Resolve credentials: a key typed into the app wins, then
/// `ANTHROPIC_API_KEY`, then an `ant auth login` profile.
pub fn resolve_credential(ui_key: &str) -> Result<Credential, String> {
    let ui_key = ui_key.trim();
    if !ui_key.is_empty() {
        return Ok(Credential::ApiKey(ui_key.to_owned()));
    }
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
        if !key.trim().is_empty() {
            return Ok(Credential::ApiKey(key.trim().to_owned()));
        }
    }
    if let Some(token) = ant_access_token() {
        return Ok(Credential::Bearer(token));
    }
    Err(
        "No credentials found. Run `ant auth login`, set ANTHROPIC_API_KEY, \
         or paste an API key in Settings. \
         For a free option, choose another provider in Settings."
            .into(),
    )
}

fn ant_access_token() -> Option<String> {
    let mut cmd = Command::new("ant");
    cmd.args(["auth", "print-credentials", "--access-token"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let token = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!token.is_empty()).then_some(token)
}

pub struct Request {
    pub credential: Credential,
    pub model: String,
    pub system: String,
    pub user: String,
    pub effort: &'static str,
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
    let body = json!({
        "model": req.model.trim(),
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "thinking": { "type": "adaptive" },
        "output_config": { "effort": req.effort },
        "fallbacks": "default",
        "system": req.system,
        "messages": [{ "role": "user", "content": req.user }],
    });

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // Long explanations of big files can stream for many minutes.
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;

    let mut builder = client
        .post(API_URL)
        .header("content-type", "application/json")
        .header("anthropic-version", API_VERSION)
        .header("anthropic-beta", FALLBACK_BETA)
        .body(body.to_string());
    builder = match &req.credential {
        Credential::ApiKey(k) => builder.header("x-api-key", k),
        Credential::Bearer(t) => builder.bearer_auth(t),
    };

    let resp = builder.send().map_err(|e| format!("Network error: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().unwrap_or_default();
        return Err(describe_http_error(status.as_u16(), &text));
    }

    let reader = BufReader::new(resp);
    let mut stop_reason: Option<String> = None;
    let mut refusal_category: Option<String> = None;
    let mut output_tokens = 0u64;
    let mut last_model = String::new();

    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let line = line.map_err(|e| format!("Stream interrupted: {e}"))?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };

        match ev["type"].as_str().unwrap_or_default() {
            "message_start" => {
                if let Some(m) = ev["message"]["model"].as_str() {
                    last_model = m.to_owned();
                    send(StreamEvent::Model(last_model.clone()));
                }
            }
            "content_block_start" => {
                let block = &ev["content_block"];
                match block["type"].as_str().unwrap_or_default() {
                    "thinking" | "redacted_thinking" => send(StreamEvent::Thinking(String::new())),
                    "fallback" => {
                        let from = block["from"]["model"]
                            .as_str()
                            .unwrap_or(&last_model)
                            .to_owned();
                        let to = block["to"]["model"].as_str().unwrap_or("?").to_owned();
                        last_model = to.clone();
                        send(StreamEvent::Model(to.clone()));
                        send(StreamEvent::FellBack { from, to });
                    }
                    _ => {}
                }
            }
            "content_block_delta" => match ev["delta"]["type"].as_str() {
                Some("text_delta") => {
                    if let Some(t) = ev["delta"]["text"].as_str() {
                        send(StreamEvent::Text(t.to_owned()));
                    }
                }
                Some("thinking_delta") => {
                    if let Some(t) = ev["delta"]["thinking"].as_str() {
                        send(StreamEvent::Thinking(t.to_owned()));
                    }
                }
                _ => {}
            },
            "message_delta" => {
                if let Some(r) = ev["delta"]["stop_reason"].as_str() {
                    stop_reason = Some(r.to_owned());
                }
                if let Some(c) = ev["delta"]["stop_details"]["category"].as_str() {
                    refusal_category = Some(c.to_owned());
                }
                if let Some(n) = ev["usage"]["output_tokens"].as_u64() {
                    output_tokens = n;
                }
            }
            "error" => {
                let msg = ev["error"]["message"].as_str().unwrap_or("unknown error");
                let kind = ev["error"]["type"].as_str().unwrap_or("error");
                return Err(format!("API error ({kind}): {msg}"));
            }
            "message_stop" => break,
            _ => {}
        }
    }

    Ok(match stop_reason.as_deref() {
        Some("end_turn") | Some("stop_sequence") => Outcome::Complete {
            output_tokens: Some(output_tokens),
        },
        Some("refusal") => Outcome::Refused {
            category: refusal_category,
        },
        Some("max_tokens") => Outcome::Truncated,
        Some(other) => Outcome::Other(other.to_owned()),
        None => Outcome::Other("stream ended without a stop reason".into()),
    })
}

fn describe_http_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(500).collect());
    let hint = match status {
        401 => " Check your API key or run `ant auth login` again.",
        403 => " Your key doesn't have access to this model or feature.",
        413 => " The code is too large for one request.",
        429 => " Rate limited; wait a moment and try again.",
        529 => " The API is overloaded; try again shortly.",
        _ => "",
    };
    format!("HTTP {status}: {detail}{hint}")
}
