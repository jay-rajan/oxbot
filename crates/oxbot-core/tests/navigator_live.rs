//! Tries the browsing helper (`browse`) on real websites with a real model:
//! the native browser, headless, driven by `oxbot_loop`'s navigator with
//! each move asked of a model on Vertex (Google Cloud), to compare models.
//!
//! Ignored by default (it uses the network and costs a little):
//! `NAV_MODELS="openai/gpt-oss-120b-maas,google/gemini-3.8-flash" NAV_RUNS=2
//!  NAV_OUT=/tmp/nav.jsonl cargo test -p oxbot-core --test navigator_live -- --ignored --nocapture`
//! with `gcloud` signed in to the project in `NAV_PROJECT` (default
//! oxbot-platform).
#![allow(clippy::unwrap_used, reason = "a live trial may panic")]
#![allow(
    clippy::too_many_lines,
    reason = "one walk through every task and model"
)]
#![allow(
    clippy::print_stdout,
    reason = "a live trial prints each run as it ends"
)]

use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures_util::future::BoxFuture;
use oxbot_browser::{Browser, BrowserSpec, CamoufoxTool, Tools, ToolsConfig};
use oxbot_engine::CallKind;
use oxbot_llm::{ErrorKind, LlmError, Message, ToolSpec};
use oxbot_loop::ModelCaller;
use oxbot_loop::tools::browse::{Brief, run_standalone};
use oxbot_loop::tools::browser::{BrowserOutput, BrowserTools};
use serde_json::{Value, json};

/// The native browser through its local endpoint.
#[derive(Debug)]
struct Native {
    endpoint: String,
    work: std::path::PathBuf,
    client: reqwest::Client,
}

impl BrowserTools for Native {
    fn specs(&self) -> BoxFuture<'_, Result<Vec<ToolSpec>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn call(&self, name: &str, args: Value) -> BoxFuture<'_, Result<BrowserOutput, String>> {
        let body = json!({"name": name, "args": args, "workspace": self.work, "operation": format!("op-{}", u128::from(std::process::id()) * 1_000_000 + u128::from(rand_u32()))});
        Box::pin(async move {
            let resp = self
                .client
                .post(&self.endpoint)
                .header("content-type", "application/json")
                .body(serde_json::to_vec(&body).unwrap())
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|e| {
                format!(
                    "{e}: {}",
                    String::from_utf8_lossy(&bytes)
                        .chars()
                        .take(300)
                        .collect::<String>()
                )
            })?;
            let text = v["text"]
                .as_str()
                .map_or_else(|| v.to_string(), str::to_owned);
            Ok(BrowserOutput {
                text,
                images: 0,
                is_error: v["isError"].as_bool().unwrap_or(false) || v["error"].is_string(),
            })
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

fn rand_u32() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

/// One model on Vertex's OpenAI-style endpoint, counting what it used.
struct Vertex {
    model: String,
    url: String,
    token: String,
    client: reqwest::Client,
    used: Mutex<Used>,
}

#[derive(Debug, Default, Clone)]
struct Used {
    requests: u32,
    input: u64,
    output: u64,
    ms: u128,
}

impl ModelCaller for Vertex {
    fn call(
        &self,
        _kind: CallKind,
        messages: Vec<Message>,
        max_tokens: u32,
    ) -> BoxFuture<'_, Result<String, LlmError>> {
        let msgs: Vec<Value> = messages
            .iter()
            .map(|m| json!({"role": format!("{:?}", m.role).to_lowercase(), "content": m.text()}))
            .collect();
        let body = json!({"model": self.model, "messages": msgs, "max_tokens": max_tokens});
        Box::pin(async move {
            let started = Instant::now();
            let mut last = String::new();
            for attempt in 0..4 {
                let resp = self
                    .client
                    .post(&self.url)
                    .bearer_auth(&self.token)
                    .header("content-type", "application/json")
                    .body(serde_json::to_vec(&body).unwrap())
                    .send()
                    .await
                    .map_err(|e| LlmError::new(ErrorKind::Network, e.to_string()))?;
                let status = resp.status().as_u16();
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| LlmError::new(ErrorKind::Network, e.to_string()))?;
                if matches!(status, 429 | 500 | 503) && attempt < 3 {
                    tokio::time::sleep(std::time::Duration::from_secs(5 * (attempt + 1))).await;
                    last = String::from_utf8_lossy(&bytes).chars().take(200).collect();
                    continue;
                }
                let v: Value = serde_json::from_slice(&bytes)
                    .map_err(|e| LlmError::new(ErrorKind::Protocol, format!("{status}: {e}")))?;
                if status != 200 {
                    return Err(LlmError::new(
                        ErrorKind::Protocol,
                        format!(
                            "{status}: {}",
                            v.to_string().chars().take(200).collect::<String>()
                        ),
                    ));
                }
                let mut used = self.used.lock().unwrap();
                used.requests += 1;
                used.input += v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
                used.output += v["usage"]["completion_tokens"].as_u64().unwrap_or(0)
                    + v["usage"]["completion_tokens_details"]["reasoning_tokens"]
                        .as_u64()
                        .unwrap_or(0);
                used.ms += started.elapsed().as_millis();
                return Ok(v["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned());
            }
            Err(LlmError::new(ErrorKind::Network, last))
        })
    }
}

/// A task: a brief and what a right report contains (any of the
/// alternatives in each group; empty: judged by hand).
struct Task {
    name: &'static str,
    start: &'static str,
    goal: &'static str,
    report: &'static str,
    right: &'static [&'static [&'static str]],
}

const TASKS: &[Task] = &[
    Task {
        name: "school_break",
        start: "https://tecumseh.peelschools.org/",
        goal: "Find when students at this school go back to school after the 2026-27 winter break (Peel District School Board's school year calendar).",
        report: "the date students return, and the page it's on",
        right: &[&["Jan 4", "January 4", "2027-01-04", "Jan. 4", "4 January"]],
    },
    Task {
        name: "census",
        start: "https://en.wikipedia.org/wiki/Mississauga",
        goal: "Find Mississauga's population in the 2021 Canadian census.",
        report: "the number",
        right: &[&["717,961", "717961", "717 961"]],
    },
    Task {
        name: "book_price",
        start: "https://books.toscrape.com/",
        goal: "Find the price of the book \"Sapiens: A Brief History of Humankind\" on this shop.",
        report: "the price",
        right: &[&["54.23"]],
    },
    Task {
        name: "library_hours",
        start: "https://www.mississauga.ca/library/",
        goal: "Find Mississauga's Central Library opening hours on Sundays.",
        report: "the Sunday hours, and the page they're on",
        right: &[],
    },
    Task {
        name: "skating",
        start: "https://www.mississauga.ca/",
        goal: "Find upcoming public (leisure) skating times at any City of Mississauga arena this weekend, December 5-6, 2026.",
        report: "up to 3 sessions: arena, day, time",
        right: &[],
    },
];

#[tokio::test]
#[ignore = "live: real websites and a paid model"]
async fn navigator_models_on_real_websites() {
    let models: Vec<String> = std::env::var("NAV_MODELS")
        .unwrap_or_else(|_| "openai/gpt-oss-120b-maas".into())
        .split(',')
        .map(str::to_owned)
        .collect();
    let runs: usize = std::env::var("NAV_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let only = std::env::var("NAV_TASKS").ok();
    let out = std::env::var("NAV_OUT").unwrap_or_else(|_| "/tmp/navigator-live.jsonl".into());
    let project = std::env::var("NAV_PROJECT").unwrap_or_else(|_| "oxbot-platform".into());
    // A token lasts an hour: a fresh one for each run.
    let token = || {
        String::from_utf8(
            std::process::Command::new("gcloud")
                .args(["auth", "print-access-token"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&out)
        .unwrap();

    let Some(mut tool) = CamoufoxTool::in_checkout() else {
        panic!("build the browser first: node scripts/camoufox/build.mjs");
    };
    tool.headless = std::env::var_os("NAV_VISIBLE").is_none();
    for task in TASKS.iter().filter(|t| {
        only.as_deref()
            .is_none_or(|o| o.split(',').any(|n| n == t.name))
    }) {
        for model in &models {
            for run in 0..runs {
                // A fresh browser each run: nothing remembered between them.
                let tmp = tempfile::tempdir().unwrap();
                let work = tmp.path().join("work");
                tokio::fs::create_dir_all(&work).await.unwrap();
                let tools = Tools::new(ToolsConfig {
                    camoufox: Some(tool.clone()),
                    ..ToolsConfig::in_home(tmp.path())
                });
                let browser = Browser::new(
                    &tools,
                    BrowserSpec {
                        label: "navigator trial".into(),
                        profile_dir: tmp.path().join("profile"),
                        downloads: work.join("downloads"),
                    },
                )
                .unwrap();
                browser.set_user(Some("navigator-trial".into()));
                browser.ensure_running().await.unwrap();
                browser.set_downloads(&work.join("downloads")).await;
                let native: Arc<dyn BrowserTools> = Arc::new(Native {
                    endpoint: browser.endpoint().to_owned(),
                    work: work.clone(),
                    client: reqwest::Client::new(),
                });
                let caller = Vertex {
                    model: model.clone(),
                    url: format!(
                        "https://aiplatform.googleapis.com/v1/projects/{project}/locations/global/endpoints/openapi/chat/completions"
                    ),
                    token: token(),
                    client: reqwest::Client::new(),
                    used: Mutex::new(Used::default()),
                };
                let brief = Brief {
                    goal: task.goal.to_owned(),
                    start: Some(task.start.to_owned()),
                    report: Some(task.report.to_owned()),
                    steps: 15,
                    ..Brief::default()
                };
                let started = Instant::now();
                let (done, url) = run_standalone(&brief, native, &caller, &work).await;
                let secs = started.elapsed().as_secs_f64();
                browser.shutdown().await;
                let used = caller.used.lock().unwrap().clone();
                let report = done.report.clone().unwrap_or_default();
                let right = if task.right.is_empty() {
                    Value::Null
                } else {
                    json!(
                        task.right
                            .iter()
                            .all(|any| any.iter().any(|w| report.contains(w)))
                    )
                };
                let row = json!({
                    "task": task.name, "model": model, "run": run, "right": right,
                    "finished": done.report.is_some(), "stopped": done.stopped, "report": report,
                    "moves": done.log.len(), "log": done.log, "url": url, "seconds": secs,
                    "requests": used.requests, "input": used.input, "output": used.output, "model_ms": used.ms,
                });
                println!(
                    "{} {} #{run}: right={right} moves={} {:.0}s in={} out={} | {}",
                    task.name,
                    model,
                    done.log.len(),
                    secs,
                    used.input,
                    used.output,
                    report
                        .chars()
                        .take(120)
                        .collect::<String>()
                        .replace('\n', " ")
                );
                writeln!(file, "{row}").unwrap();
            }
        }
    }
}
