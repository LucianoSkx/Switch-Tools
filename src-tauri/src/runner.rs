use crate::core::*;
use crate::nro::*;
use crate::ops::*;
use crate::tools::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

pub(crate) fn emit_progress(tx: &ProgressTx, pct: u32, state: String) {
    // Skip tqdm-style bar lines: log only meaningful events.
    if !state.is_empty() && !state.contains('%') {
        app_log(&format!("INFO {state}"));
    }
    let _ = tx.send((pct, state));
}

pub(crate) fn check_cancel() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}

pub fn op_cancel() {
    CANCELLED.store(true, Ordering::SeqCst);
    if let Ok(mut active) = ACTIVE.lock() {
        if let Some(child) = active.as_mut() {
            let _ = child.kill();
        }
    }
}

// ---------- TitleID generator (Switch Tools: GENERATETITLEID) ----------

pub(crate) struct RunOutcome {
    pub(crate) output: String,
    pub(crate) cancelled: bool,
}

pub(crate) fn squirrel_paths() -> (PathBuf, PathBuf) {
    let dir = app_dir().join("squirrel");
    let list = dir.join("list.txt");
    (dir, list)
}

pub(crate) fn write_list_file(lines: &[String]) -> std::io::Result<()> {
    let (dir, list) = squirrel_paths();
    fs::create_dir_all(&dir)?;
    let mut f = File::create(&list)?;
    for line in lines {
        writeln!(f, "{}", line)?;
    }
    Ok(())
}

/// Spawn the helper, capture stdout+stderr (Switch Tools merges both) and honour
/// `op_cancel` by killing the child held in ACTIVE.
pub(crate) fn run_external(exe: &Path, plan: &Planned, tx: &ProgressTx) -> Result<RunOutcome, String> {
    // Fresh work dir per run: list.txt is rewritten and a stale output file
    // must never be picked up as this run's result.
    if plan.tool == "squirrel" {
        let (dir, _) = squirrel_paths();
        let _ = fs::remove_dir_all(&dir);
    }
    if let Some(lines) = &plan.list {
        write_list_file(lines).map_err(|e| format!("couldn't write list.txt: {}", e))?;
    }

    let mut child = Command::new("nice")
        .arg("-n")
        .arg("10")
        .arg(exe)
        .env("PYTHONUNBUFFERED", "1")
        .args(&plan.argv)
        .current_dir(&plan.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            app_log(&format!("ERROR failed to run bin/{}: {e}", plan.tool));
            format!("failed to run bin/{}: {}", plan.tool, e)
        })?;
    app_log(&format!("RUN bin/{} {}", plan.tool, plan.argv.join(" ")));

    let mut out_pipe = child.stdout.take().expect("piped stdout");
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        buf
    });
    let mut err_pipe = child.stderr.take().expect("piped stderr");

    if let Ok(mut guard) = ACTIVE.lock() {
        *guard = Some(child);
    }

    let mut err_buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !check_cancel() {
        match err_pipe.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                err_buf.extend_from_slice(&tmp[..n]);
                let chunk = String::from_utf8_lossy(&tmp[..n]);
                for seg in chunk.split(|c: char| c == '\r' || c == '\n') {
                    let t = seg.trim();
                    if t.is_empty() {
                        continue;
                    }
                    // Live progress: squirrel prints percentage bars; they drive
                    // the status bar but stay out of the log (they'd flood it).
                    let mut bar = false;
                    if let Some(pos) = t.rfind('%') {
                        let mut i = pos;
                        while i > 0 && t.as_bytes()[i - 1].is_ascii_digit() {
                            i -= 1;
                        }
                        if i < pos {
                            if let Ok(pct) = t[i..pos].parse::<u32>() {
                                emit_progress(tx, pct, t.to_string());
                                bar = true;
                            }
                        }
                    }
                    if bar {
                        continue;
                    }
                    let _ = tx.send((0, format!("LOG: {}", t)));
                    if !t.contains('%') {
                        app_log(t);
                    }
                }
            }
            Err(_) => break,
        }
    }

    if let Ok(mut guard) = ACTIVE.lock() {
        if let Some(mut child) = guard.take() {
            if check_cancel() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
    let stdout = out_thread.join().unwrap_or_default();
    app_log(&format!(
        "DONE bin/{}{}",
        plan.tool,
        if check_cancel() { " (cancelled)" } else { "" }
    ));
    Ok(RunOutcome {
        output: format!("{}{}", String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&err_buf)),
        cancelled: check_cancel(),
    })
}
