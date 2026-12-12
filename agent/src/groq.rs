//! Minimal Groq (OpenAI-compatible) client with retry + graceful fallbacks.

use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

/// Longest rate-limit wait we sit through (one per-minute window). Anything longer means the model's
/// daily/minute budget is spent — switch model instead of burning Actions minutes.
const MAX_WAIT_SECS: f64 = 65.0;

pub struct Groq {
    http: reqwest::Client,
    key: String,
    base: String,
    /// Models that hit their rate limit during this run; skipped from then on.
    exhausted: Mutex<HashSet<String>>,
}

impl Groq {
    pub fn new(key: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(150))
            .build()?;
        Ok(Self { http, key, base: std::env::var("GROQ_BASE_URL").unwrap_or_else(|_| "https://api.groq.com/openai/v1".into()), exhausted: Mutex::new(HashSet::new()) })
    }

    fn mark_exhausted(&self, model: &str) {
        eprintln!("  {model}: rate limit reached — skipping it for the rest of this run");
        self.exhausted.lock().unwrap().insert(model.to_string());
    }

    pub fn is_exhausted(&self, model: &str) -> bool {
        self.exhausted.lock().unwrap().contains(model)
    }

    /// Try each model in order (skipping rate-limited ones) until one succeeds.
    pub async fn chat_any(&self, models: &[String], build: impl Fn(&str) -> Value) -> Result<(String, Value)> {
        let mut last = anyhow!("no live model available");
        for m in models {
            if self.is_exhausted(m) {
                continue;
            }
            match self.chat(build(m)).await {
                Ok(v) => return Ok((m.clone(), v)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Ask Groq which models are live right now.
    pub async fn live_models(&self) -> Result<Vec<String>> {
        let v: Value = self
            .http
            .get(format!("{}/models", self.base))
            .bearer_auth(&self.key)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let mut ids = Vec::new();
        if let Some(arr) = v["data"].as_array() {
            for m in arr {
                if m["active"].as_bool() == Some(false) {
                    continue;
                }
                if let Some(id) = m["id"].as_str() {
                    ids.push(id.to_string());
                }
            }
        }
        Ok(ids)
    }

    /// POST /chat/completions. Retries 429/5xx (honouring retry-after) and, on a 400,
    /// retries once without optional params a model may not support.
    pub async fn chat(&self, mut body: Value) -> Result<Value> {
        let model = body["model"].as_str().unwrap_or("").to_string();
        if self.is_exhausted(&model) {
            return Err(anyhow!("{model} is rate-limited for this run"));
        }
        let mut stripped = false;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let sent = self
                .http
                .post(format!("{}/chat/completions", self.base))
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await;
            let resp = match sent {
                Ok(r) => r,
                Err(e) if attempt < 3 => {
                    eprintln!("  network error ({e}), retrying");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let status = resp.status();
            if status.as_u16() == 429 || status.is_server_error() {
                let wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok())
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(10.0 * attempt as f64);
                if status.as_u16() == 429 && (wait > MAX_WAIT_SECS || attempt >= 3) {
                    self.mark_exhausted(&model);
                    return Err(anyhow!("{model} rate-limited (retry after {wait:.0}s)"));
                }
                if attempt >= 3 {
                    return Err(anyhow!("Groq returned {status} after {attempt} attempts"));
                }
                eprintln!("  Groq {status}; waiting {wait:.0}s");
                tokio::time::sleep(Duration::from_secs_f64(wait + 1.0)).await;
                continue;
            }
            let text = resp.text().await?;
            if status.as_u16() == 400 && !stripped {
                if let Some(o) = body.as_object_mut() {
                    for k in ["response_format", "reasoning_effort", "reasoning_format"] {
                        o.remove(k);
                    }
                }
                stripped = true;
                eprintln!("  Groq 400 ({}); retrying without optional params", short(&text, 200));
                continue;
            }
            if !status.is_success() {
                return Err(anyhow!("Groq {status}: {}", short(&text, 300)));
            }
            return Ok(serde_json::from_str(&text)?);
        }
    }
}

pub fn content(v: &Value) -> String {
    v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string()
}

pub fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Pull the first JSON value out of model text (handles ```json fences,
/// <think> blocks and chatter around the JSON).
pub fn extract_json(text: &str) -> Option<Value> {
    let mut t = text.to_string();
    while let (Some(a), Some(b)) = (t.find("<think>"), t.find("</think>")) {
        if b < a {
            break;
        }
        t.replace_range(a..b + "</think>".len(), "");
    }
    for (i, c) in t.char_indices() {
        if c == '{' || c == '[' {
            let mut it = serde_json::Deserializer::from_str(&t[i..]).into_iter::<Value>();
            if let Some(Ok(v)) = it.next() {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_extraction() {
        let a = extract_json("<think>hmm {x}</think>Here you go:\n```json\n[{\"title\":\"RPG Dev\"}]\n```").unwrap();
        assert_eq!(a[0]["title"], "RPG Dev");
        let o = extract_json("Sure! {\"results\": [{\"i\": 0, \"score\": 81}]} done").unwrap();
        assert_eq!(o["results"][0]["score"], 81);
        assert!(extract_json("no json here").is_none());
    }

    #[test]
    fn model_pick() {
        let live: Vec<String> = ["openai/gpt-oss-20b", "qwen/qwen3-32b"].iter().map(|s| s.to_string()).collect();
        let pref = vec!["openai/gpt-oss-120b".to_string(), "openai/gpt-oss-20b".to_string()];
        assert_eq!(pick_model(&live, &pref, |_| false).unwrap(), "openai/gpt-oss-20b");
        assert_eq!(pick_model(&live, &["gone".into()], |id| id.contains("qwen")).unwrap(), "qwen/qwen3-32b");
    }
}

#[allow(dead_code)]
/// Pick the first preferred model that is live, else the first live id matching `fallback`.
pub fn pick_model(live: &[String], preferred: &[String], fallback: impl Fn(&str) -> bool) -> Option<String> {
    pick_models(live, preferred, fallback).into_iter().next()
}

/// All usable models in priority order: live preferred ones, then other live matches.
/// Each Groq model has its own free quota, so backups keep a run going.
pub fn pick_models(live: &[String], preferred: &[String], fallback: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = preferred.iter().filter(|p| live.contains(p)).cloned().collect();
    for l in live {
        if fallback(l) && !out.contains(l) {
            out.push(l.clone());
        }
    }
    out
}
