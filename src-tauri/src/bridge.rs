//! Headless backend protocol for the Flutter frontend: JSON lines in
//! (`{"kind": "tool"|"split"|"merge"|"fat32"|"info"|"config_get"|"config_save"|"cancel", ...}`),
//! JSON lines out (`progress` events, then one `done` per job).

use crate::core::*;
use crate::ops::*;
use crate::runner::*;
use crate::tools::*;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;
use std::time::Duration;

enum Request {
    Job(Job),
    Cancel,
    ConfigGet,
    ConfigSave(Config),
    Info,
}

enum Job {
    Tool(ToolRequest),
    Split(SplitRequest),
    Merge(MergeRequest),
    Fat32(Fat32Request),
}

fn parse_request(v: &Value) -> Option<Request> {
    match v.get("kind")?.as_str()? {
        // Ops nest their payload under "request" (MergeRequest has its own "kind" field).
        "tool" => serde_json::from_value(v.clone()).ok().map(|r| Request::Job(Job::Tool(r))),
        "split" => serde_json::from_value(v.get("request")?.clone()).ok().map(|r| Request::Job(Job::Split(r))),
        "merge" => serde_json::from_value(v.get("request")?.clone()).ok().map(|r| Request::Job(Job::Merge(r))),
        "fat32" => serde_json::from_value(v.get("request")?.clone()).ok().map(|r| Request::Job(Job::Fat32(r))),
        "cancel" => Some(Request::Cancel),
        "config_get" => Some(Request::ConfigGet),
        "config_save" => serde_json::from_value(v.get("config")?.clone())
            .ok()
            .map(Request::ConfigSave),
        "info" => Some(Request::Info),
        _ => None,
    }
}

fn emit(out: &mut impl Write, v: &Value) {
    if let Ok(line) = serde_json::to_string(v) {
        let _ = writeln!(out, "{}", line);
        let _ = out.flush();
    }
}

pub fn serve() {
    let (tx, rx) = mpsc::channel::<Request>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let reader = BufReader::new(stdin.lock());
        for line in reader.lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(req) = parse_request(&v) {
                if tx.send(req).is_err() {
                    break;
                }
            }
        }
    });

    let mut out = std::io::stdout().lock();
    let mut queue: VecDeque<Request> = VecDeque::new();
    loop {
        let req = match queue.pop_front() {
            Some(r) => r,
            None => match rx.recv() {
                Ok(r) => r,
                Err(_) => break,
            },
        };
        match req {
            Request::Cancel => op_cancel(),
            Request::ConfigGet => {
                emit(&mut out, &json!({ "type": "config", "config": load_config() }));
            }
            Request::ConfigSave(c) => {
                save_config(&c);
                emit(&mut out, &json!({ "type": "ok" }));
            }
            Request::Info => {
                let keys = keys_status();
                emit(
                    &mut out,
                    &json!({
                        "type": "info",
                        "keys": { "found": keys.found, "path": keys.path },
                        "usb": usb_devices(),
                        "app_dir": app_dir().display().to_string(),
                        "version": env!("CARGO_PKG_VERSION"),
                    }),
                );
            }
            Request::Job(job) => {
                if let Some(stashed) = run_job(&mut out, job, &rx) {
                    queue.push_front(stashed);
                }
            }
        }
    }
}

/// Runs one job, forwarding progress; returns a request received meanwhile
/// (usually `cancel`, already applied) to be handled by the caller.
fn run_job(
    out: &mut impl Write,
    job: Job,
    rx: &mpsc::Receiver<Request>,
) -> Option<Request> {
    app_log_reset();
    match &job {
        Job::Tool(r) => app_log(&format!("=== {} started, {} input(s)", r.feature, r.inputs.len())),
        Job::Split(r) => app_log(&format!("=== splitting started, inputs: {}", r.inputs.join(", "))),
        Job::Merge(r) => app_log(&format!("=== merging started, input: {} ({})", r.input, r.kind)),
        Job::Fat32(r) => app_log(&format!("=== fat32-format started on {} (label: {})", r.mountpoint, r.label)),
    }
    let (ptx, prx) = mpsc::channel::<(u32, String)>();
    let (dtx, drx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        let payload = match job {
            Job::Tool(req) => {
                let r = tool_run(&ptx, req);
                json!({
                    "type": "done", "ok": !r.missing, "missing": r.missing,
                    "tool": r.tool, "command": r.command, "messages": r.messages,
                })
            }
            Job::Split(req) => {
                let r = split_files(&ptx, req);
                json!({ "type": "done", "ok": r.ok, "messages": r.messages })
            }
            Job::Merge(req) => {
                let r = merge_files(&ptx, req);
                json!({ "type": "done", "ok": r.ok, "messages": r.messages })
            }
            Job::Fat32(req) => {
                let r = fat32_format(req);
                json!({ "type": "done", "ok": r.ok, "messages": r.messages })
            }
        };
        let _ = dtx.send(payload);
    });

    let mut stash: Option<Request> = None;
    loop {
        match prx.recv_timeout(Duration::from_millis(50)) {
            Ok((pct, state)) => {
                emit(out, &json!({ "type": "progress", "pct": pct, "state": state }));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(done) = drx.try_recv() {
                    while let Ok((pct, state)) = prx.try_recv() {
                        emit(out, &json!({ "type": "progress", "pct": pct, "state": state }));
                    }
                    emit(out, &done);
                    return stash;
                }
                match rx.try_recv() {
                    Ok(Request::Cancel) => op_cancel(),
                    Ok(other) => {
                        if stash.is_none() {
                            stash = Some(other);
                        }
                    }
                    Err(_) => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Ok(done) = drx.try_recv() {
                    emit(out, &done);
                }
                return stash;
            }
        }
    }
}
