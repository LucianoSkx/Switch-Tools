use crate::core::*;
use crate::nro::*;
use crate::ops::*;
use crate::runner::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

#[derive(Deserialize)]
pub struct ToolRequest {
    pub feature: String,
    /// Paths selected in the dialog, in Switch Tools' order.
    pub inputs: Vec<String>,
    /// Extra options (compression level, title id, app name, …).
    pub opts: serde_json::Value,
}

#[derive(Serialize, Debug)]
pub struct ToolRun {
    pub missing: bool,
    pub tool: String,
    pub command: String,
    pub messages: Vec<String>,
}

/// One helper invocation: exact argv, the working directory Switch Tools uses for the
/// feature (`cd /D …` before the command), and the list.txt content SAK
/// pre-writes for squirrel's `-tfile`.
pub(crate) struct Planned {
    pub(crate) tool: String,
    pub(crate) argv: Vec<String>,
    pub(crate) cwd: PathBuf,
    pub(crate) list: Option<Vec<String>>,
}

pub(crate) fn ps(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(crate) fn sv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

pub(crate) fn keys_path() -> PathBuf {
    let prod = bin_dir().join("prod.keys");
    if prod.is_file() {
        prod
    } else {
        bin_dir().join("keys.dat")
    }
}

pub(crate) fn feature_verb(feature: &str) -> &str {
    match feature {
        "xci-to-nsp" | "nsp-to-xci" => "Converting",
        "patch-nsp" | "patch-xci" => "Patching",
        "update-xci" | "update-nsp" => "Updating",
        "compress" => "Compressing",
        "decompress" => "Decompressing",
        "extract-fw" => "Extracting FW",
        "extract-save" => "Extraction",
        other => other,
    }
}

/// Build the invocation for one run. `input` is the file for per-file features
/// (the loop drivers); whole-batch features (update) use `req.inputs` instead.
pub(crate) fn build_plan(req: &ToolRequest, input: &str) -> Result<Planned, String> {
    let keys = ps(&keys_path());
    let sq_dir = app_dir().join("squirrel");
    let sq_list = sq_dir.join("list.txt");
    let opts = &req.opts;
    let opt_str = |k: &str, d: &str| -> String {
        opts.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string()
    };

    let (tool, argv, cwd, list) = match req.feature.as_str() {
        "xci-to-nsp" => {
            let mut a = sv(&["-r", "-k"]);
            a.push(keys);
            a.push(input.to_string());
            ("4nxci".to_string(), a, app_dir(), None)
        }
        "patch-nsp" => {
            let mut a = sv(&["-k"]);
            a.push(keys);
            a.push("-t".to_string());
            a.push(ps(&app_dir().join("renxpack_extracted_nsp")));
            a.push("-o".to_string());
            a.push(ps(&app_dir()));
            a.push(input.to_string());
            ("renxpack".to_string(), a, app_dir(), None)
        }
        "update-xci" | "update-nsp" => {
            let kind = if req.feature == "update-xci" { "xci" } else { "nsp" };
            let mut a = sv(&[
                "-b", "65536", "-pv", "false", "-kp", "false", "--RSVcap", "268435656",
                "-fat", "exfat", "-fx", "files", "-ND", "true", "-t", kind,
            ]);
            a.push("-o".to_string());
            a.push(ps(&sq_dir));
            a.push("-tfile".to_string());
            a.push(ps(&sq_list));
            a.extend(sv(&["-roma", "TRUE", "-dmul", "calculate"]));
            ("squirrel".to_string(), a, bin_dir(), Some(req.inputs.clone()))
        }
        "nsp-to-xci" => {
            // Switch Tools' own `buffer=-b 65536` typo kept verbatim (script.au3:17320).
            let mut a = sv(&[
                "buffer=-b", "65536", "-pv", "false", "-kp", "false", "--RSVcap", "268435656",
                "-fat", "exfat", "-fx", "files", "-ND", "true", "-o",
            ]);
            a.push(ps(&sq_dir));
            a.extend(sv(&["-t", "xci", "-dc"]));
            a.push(input.to_string());
            ("squirrel".to_string(), a, bin_dir(), None)
        }
        "patch-xci" => {
            let mut a = sv(&[
                "-b", "65536", "-pv", "true", "-kp", "0", "--RSVcap", "0", "-fat", "exfat",
                "-fx", "files", "-ND", "true", "-o",
            ]);
            a.push(ps(&sq_dir));
            a.extend(sv(&["-t", "xci", "-dc"]));
            a.push(input.to_string());
            ("squirrel".to_string(), a, bin_dir(), None)
        }
        "compress" => {
            let mut a = sv(&["-b", "65536", "-o"]);
            a.push(ps(&sq_dir));
            a.push("-tfile".to_string());
            a.push(ps(&sq_list));
            a.push("--compress".to_string());
            // Switch Tools level words onto zstd: squirrel int-parses the
            // value, so a word would fall back to 17 for every choice.
            a.push(match opt_str("level", "AVERAGE").as_str() {
                "FAST" => "3".to_string(),
                "INTERMEDIATE" => "9".to_string(),
                "HARD" => "19".to_string(),
                _ => "17".to_string(),
            });
            a.extend(sv(&["--threads", "0", "-ND", "true", "--fexport"]));
            a.push(opt_str("ext", "nsz"));
            ("squirrel".to_string(), a, bin_dir(), Some(vec![input.to_string()]))
        }
        "decompress" => {
            let mut a = sv(&["-b", "65536", "-o"]);
            a.push(ps(&sq_dir));
            a.push("-tfile".to_string());
            a.push(ps(&sq_list));
            a.extend(sv(&["--decompress", "auto"]));
            ("squirrel".to_string(), a, bin_dir(), Some(vec![input.to_string()]))
        }
        "extract-fw" => {
            let mut a = sv(&["-x", "-r", "-y", "-k"]);
            a.push(keys);
            a.extend(sv(&["-t", "xci", "--updatedir=tmpout"]));
            a.push(input.to_string());
            ("hactool".to_string(), a, app_dir(), None)
        }
        "extract-save" => {
            let mut a = sv(&["-k"]);
            a.push(keys);
            a.extend(sv(&["-t", "save"]));
            a.push(input.to_string());
            a.push("--outdir".to_string());
            a.push(ps(&app_dir().join(opt_str("outdir", "tmp"))));
            ("hactool".to_string(), a, app_dir(), None)
        }
        "nro-forwarder" => {
            let nro = app_dir().join("nroforwarder");
            let mut a = sv(&["-k"]);
            a.push(keys);
            for (flag, sub) in [
                ("--nspdir", "hcb_nsp"),
                ("--ncadir", "hcb_nca"),
                ("--tempdir", "hcb_tmp"),
                ("--backupdir", "hcb_back"),
                ("--controldir", "control"),
                ("--exefsdir", "exefs"),
                ("--logodir", "logo"),
                ("--romfsdir", "romfs"),
            ] {
                a.push(flag.to_string());
                a.push(ps(&nro.join(sub)));
            }
            a.extend(sv(&["--titleid"]));
            a.push(opt_str("titleid", "05D37A1090380000"));
            a.extend(sv(&["--titlename"]));
            a.push(opt_str("appname", "TITLE NAME"));
            a.extend(sv(&["--titlepublisher"]));
            a.push(opt_str("author", "AUTHOR"));
            if opts.get("nologo").and_then(|v| v.as_bool()).unwrap_or(false) {
                a.push("--nologo".to_string());
            }
            ("hacbrewpack".to_string(), a, app_dir(), None)
        }
        other => return Err(format!("Unknown feature: {}", other)),
    };

    Ok(Planned { tool, argv, cwd, list })
}

pub(crate) fn command_display(plan: &Planned) -> String {
    let mut out = plan.tool.clone();
    for a in &plan.argv {
        out.push(' ');
        if a.contains(' ') || a.contains('"') {
            out.push('"');
            out.push_str(&a.replace('"', "\\\""));
            out.push('"');
        } else {
            out.push_str(a);
        }
    }
    out
}

// ----- runner -----

/// Switch Tools' free-space gate for tool features (`Round(size/1024/1024*2, 2) + 100`
/// against the app dir). Returns the abort message when it fails.
pub(crate) fn precheck_message(feature: &str, display: &str, total_bytes: u64) -> Option<String> {
    let needed = ((total_bytes as f64 / 1_048_576.0) * 2.0 * 100.0).round() / 100.0 + MIN_FREE_MB as f64;
    let free = free_space_mb(&app_dir()) as f64;
    if free < needed {
        // Switch Tools' update flow prints "Converting for" here (copy/paste in the original).
        let verb = if feature.starts_with("update") { "Converting" } else { feature_verb(feature) };
        return Some(format!(
            "{} for {} aborted\nFree space is too low\nOnly {:.2}GB free\nNeeded min size: {}\n",
            verb,
            display,
            free / 1024.0,
            fmt_size(needed)
        ));
    }
    None
}

pub(crate) fn summary_lines(output: &str) -> Vec<String> {
    let mut found = false;
    let mut out = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.contains("Summary") {
            found = true;
        }
        if found && !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

/// Switch Tools (script.au3:16876): a Summary line naming an .nsp → the token after the
/// first ":" (2nd field, else 3rd), prefixed with @ScriptDir. Falls back to the
/// XCI's own directory, where 4nxci actually writes. No .nsp line, or nothing
/// on disk → None: Switch Tools splits silently or not at all.
pub(crate) fn converted_nsp(output: &str, input: &str) -> Option<PathBuf> {
    let mut token = String::new();
    for line in summary_lines(output) {
        // Switch Tools: StringInStr is case-insensitive.
        if !line.to_ascii_lowercase().contains(".nsp") {
            continue;
        }
        // StringSplit(line, ":") is 1-based: [2] after the 1st colon, [3] after the 2nd.
        let fields: Vec<&str> = line.split(':').collect();
        let mut field = fields.get(1).copied().unwrap_or("");
        let mut lfield = field.to_ascii_lowercase();
        if !lfield.contains(".nsp") {
            field = fields.get(2).copied().unwrap_or("");
            lfield = field.to_ascii_lowercase();
        }
        if let Some(i) = lfield.find(".nsp") {
            token = field[..i + 4].trim().to_string();
            break;
        }
    }
    if token.is_empty() {
        return None;
    }
    // Windows-style tokens from the summary behave like Switch Tools' @ScriptDir & "\" & token.
    let portable = token.replace('\\', "/");
    let tok = Path::new(&portable);
    let direct = app_dir().join(tok);
    if direct.exists() {
        return Some(direct);
    }
    let src = Path::new(input);
    let name = tok.file_name()?;
    let beside = src.parent().unwrap_or(Path::new("")).join(name);
    beside.exists().then_some(beside)
}

pub(crate) fn find_newest_of_ext(dir: &Path, ext: &str) -> Option<PathBuf> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for e in fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if !(p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case(ext)).unwrap_or(false)) {
            continue;
        }
        let m = e.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| m > *t).unwrap_or(true) {
            best = Some((m, p));
        }
    }
    best.map(|(_, p)| p)
}

/// Basename of the reNXpack output named in a Summary line, with Switch Tools' rename
/// (`reNXpack` → `reNXpack_patched`), and the rename itself in the app dir.
pub(crate) fn renxpack_patched(output: &str) -> Option<String> {
    for line in output.lines() {
        let tail = match line.find(':') {
            Some(i) => line[i + 1..].trim(),
            None => line.trim(),
        };
        let end = tail.find(".nsp")? + 4;
        let path = &tail[..end];
        let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let patched = base.replace("reNXpack", "reNXpack_patched");
        if patched != base {
            let src = app_dir().join(base);
            if src.is_file() {
                let _ = fs::rename(&src, app_dir().join(&patched));
            }
            return Some(patched);
        }
    }
    None
}

pub(crate) fn fw_version(nca_names: &[String], csv: &str) -> String {
    for row in csv.lines() {
        let cols: Vec<&str> = row.split(';').collect();
        if cols.len() >= 2 {
            let (version, content_id) = (cols[0].trim(), cols[1].trim());
            if !content_id.is_empty() && nca_names.iter().any(|n| n.contains(content_id)) {
                return version.to_string();
            }
        }
    }
    String::new()
}

pub(crate) fn squirrel_output_ext(feature: &str, input: &str, opts: &serde_json::Value) -> String {
    match feature {
        "update-xci" | "nsp-to-xci" | "patch-xci" => "xci".to_string(),
        "update-nsp" => "nsp".to_string(),
        "compress" => opts.get("ext").and_then(|v| v.as_str()).unwrap_or("nsz").to_string(),
        // Decompress: .xcz → .xci, .nsz → .nsp.
        _ if input.to_lowercase().ends_with(".xcz") => "xci".to_string(),
        _ => "nsp".to_string(),
    }
}

pub(crate) fn failed_message(feature: &str, input: &str) -> String {
    match feature {
        "update-xci" => format!(
            "Updating failed {}\nSomething failed!?\nIs the selected XCI file a game and the NSP the update?\n",
            input
        ),
        "update-nsp" => format!(
            "Updating failed {}\nSomething failed!?\nIs the selected NSP file a game and the NSP the update?\n",
            input
        ),
        "nsp-to-xci" => format!(
            "Converting failed {}\nAre the keys.dat/prod.keys correct?\nIs the selected NSP file a game? (only games supported)\n",
            input
        ),
        "patch-xci" => format!(
            "Patching failed {}\nAre the keys.dat/prod.keys correct?\nIs the selected NSP file a game? (only games supported)\n",
            input
        ),
        "decompress" => format!("Decompressing failed {}\nAre the keys.dat/prod.keys correct?\n", input),
        _ => format!("{} failed {}\nAre the keys.dat/prod.keys correct?\n", feature_verb(feature), input),
    }
}

/// `fs::rename` fails with EXDEV when the input lives on another filesystem
/// than the portable folder (e.g. /tmp tmpfs vs the project disk), so fall
/// back to copy + remove instead of silently dropping the converted file.
pub(crate) fn move_into(src: &Path, dest: &Path) {
    if fs::rename(src, dest).is_err() && fs::copy(src, dest).is_ok() {
        let _ = fs::remove_file(src);
    }
}

/// Switch Tools' post-run output discovery: the helper wrote `<something>.<ext>` into
/// `squirrel/` (or Summary lines, or tmpout); move/report it like Switch Tools does.
pub(crate) fn feature_messages(req: &ToolRequest, input: &str, out: &RunOutcome) -> Vec<String> {
    let feature = req.feature.as_str();
    let verb = feature_verb(feature);

    if out.cancelled {
        return vec![format!("{} canceled {}\n", verb, input)];
    }

    match feature {
        "extract-fw" => {
            let tmpout = app_dir().join("tmpout");
            let ncas: Vec<String> = fs::read_dir(&tmpout)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| e.path().is_file())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            if ncas.is_empty() {
                let _ = fs::remove_dir_all(&tmpout);
                return vec![failed_message(feature, input)];
            }
            let csv = fs::read_to_string(bin_dir().join("fw_nca_mapping.csv")).unwrap_or_default();
            let version = fw_version(&ncas, &csv);
            let dir_name = if version.is_empty() {
                "Firmware".to_string()
            } else {
                format!("Firmware {}", version)
            };
            let dest = app_dir().join(&dir_name);
            if dest.exists() {
                let _ = fs::remove_dir_all(&dest);
            }
            if let Err(e) = fs::rename(&tmpout, &dest) {
                return vec![format!("Extracting FW failed {}\n{}\n", input, e)];
            }
            vec![format!("Extracting FW {} from {} finished.\n", version, input)]
        }
        "xci-to-nsp" => {
            let lines = summary_lines(&out.output);
            if lines.is_empty() {
                vec![format!("Converting failed {}\nAre the prod.keys correct?\n", input)]
            } else {
                vec![format!("Converting finished {}\n{}\n", input, lines.join("\n"))]
            }
        }
        "patch-nsp" => {
            let lines = summary_lines(&out.output);
            let msg = if lines.is_empty() {
                format!("Patching failed {}\nAre the prod.keys correct?\n", input)
            } else {
                let patched = renxpack_patched(&out.output).unwrap_or_else(|| "unknown".to_string());
                format!("Patching finished {}\nPatched file: {}\n{}\n", input, patched, lines.join("\n"))
            };
            let _ = fs::remove_dir_all(app_dir().join("renxpack_extracted_nsp"));
            vec![msg]
        }
        // squirrel-driven features: find the produced file and move it to the app dir.
        "update-xci" | "update-nsp" | "nsp-to-xci" | "patch-xci" | "compress" | "decompress" => {
            let ext = squirrel_output_ext(feature, input, &req.opts);
            let (sq_dir, _) = squirrel_paths();
            match find_newest_of_ext(&sq_dir, &ext) {
                Some(path) => {
                    let mut name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if feature == "patch-xci" {
                        // Switch Tools: StringReplace ".xci" → "_patched.xci".
                        name = name.replace(".xci", "_patched.xci");
                    }
                    // Decompress publishes next to its input; the GUI checks that
                    // path for conflicts, so anything else would clobber silently.
                    let dest = if feature == "decompress" {
                        Path::new(input)
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .map(Path::to_path_buf)
                            .unwrap_or_else(app_dir)
                    } else {
                        app_dir()
                    };
                    move_into(&path, &dest.join(&name));
                    let label = if feature.starts_with("update") { "updated file" } else { "converted file" };
                    vec![format!("{} finished {}\n{}: {}\n", verb, input, label, name)]
                }
                None => vec![failed_message(feature, input)],
            }
        }
        _ => vec![failed_message(feature, input)],
    }
}

pub(crate) fn local_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

/// hactoolnet save header → Switch Tools' `<timestamp> <saveid>` folder parts.
pub(crate) fn parse_save_header(output: &str) -> (bool, String, String, String, String) {
    let (mut is_save, mut title, mut user, mut save_id, mut timestamp) =
        (false, String::new(), String::new(), String::new(), String::new());
    for line in output.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 2 {
            continue;
        }
        let key = parts[0];
        let val = parts[1].trim();
        if key.contains("Title ID") {
            title = val.to_string();
        } else if key.contains("User ID") {
            user = val.to_string();
        } else if key.contains("Save ID") {
            save_id = val.to_string();
        } else if key.contains("Save Type") {
            is_save = true;
        } else if key.contains("Timestamp") && parts.len() >= 4 {
            // Switch Tools: first three ':' segments joined with '-'.
            timestamp = format!("{}-{}-{}", parts[1].trim(), parts[2].trim(), parts[3].trim());
        }
    }
    (is_save, title, user, save_id, timestamp)
}

/// Runs the helper once; returns the messages plus the raw stdout so callers
/// can keep parsing it (Switch Tools reads the Summary lines after the run).
pub(crate) fn run_single(exe: &Path, req: &ToolRequest, input: &str, tx: &ProgressTx) -> (Vec<String>, String) {
    let plan = match build_plan(req, input) {
        Ok(p) => p,
        Err(e) => return (vec![e], String::new()),
    };
    match run_external(exe, &plan, tx) {
        Ok(out) => {
            let raw = out.output.clone();
            (feature_messages(req, input, &out), raw)
        }
        Err(e) => (
            vec![format!("{} failed {}\n{}\n", feature_verb(&req.feature), input, e)],
            String::new(),
        ),
    }
}

pub fn tool_run(tx: &ProgressTx, req: ToolRequest) -> ToolRun {
    CANCELLED.store(false, Ordering::SeqCst);

    let feature = req.feature.clone();
    app_log(&format!("START {} inputs: {}", feature, req.inputs.join(", ")));
    if req.inputs.is_empty() {
        return ToolRun {
            missing: false,
            tool: feature,
            command: String::new(),
            messages: vec!["No input selected\n".to_string()],
        };
    }
    let input0 = req.inputs[0].clone();
    let plan0 = match build_plan(&req, &input0) {
        Ok(p) => p,
        Err(e) => {
            return ToolRun { missing: false, tool: feature, command: String::new(), messages: vec![e] }
        }
    };
    let command = command_display(&plan0);
    let exe = match find_tool(&plan0.tool) {
        Some(p) => p,
        None => {
            let msg = format!("couldn't find bin/{}", plan0.tool);
            return ToolRun { missing: true, tool: plan0.tool, command, messages: vec![msg] };
        }
    };

    // The forwarder is two steps; Switch Tools checks both helpers up front.
    if feature == "nro-forwarder" && find_tool("hptnacp").is_none() {
        return ToolRun {
            missing: true,
            tool: "hptnacp".to_string(),
            command: format!(
                "hptnacp --action createnacp --input {} --output {}",
                ps(&app_dir().join("nroforwarder/control.xml")),
                ps(&app_dir().join("nroforwarder/control/control.nacp"))
            ),
            messages: vec!["couldn't find bin/hptnacp".to_string()],
        };
    }

    let mut messages: Vec<String> = Vec::new();
    match feature.as_str() {
        // Switch Tools loops these per input (the progress bar advances once per file).
        "compress" | "decompress" | "extract-save" => {
            let mut had_error = false;
            let total = req.inputs.len() as u64;
            for (i, input) in req.inputs.iter().enumerate() {
                if check_cancel() {
                    messages.push(format!("{} canceled {}\n", feature_verb(&feature), input));
                    break;
                }
                // Switch Tools has no free-space gate for save extraction.
                if feature != "extract-save" {
                    if let Some(msg) = precheck_message(&feature, input, file_size(input)) {
                        messages.push(msg);
                        continue;
                    }
                }
                let plan = match build_plan(&req, input) {
                    Ok(p) => p,
                    Err(e) => {
                        had_error = true;
                        messages.push(e);
                        break;
                    }
                };
                match run_external(&exe, &plan, &tx) {
                    Ok(out) if feature == "extract-save" => {
                        // Switch Tools: hactoolnet dumps into <tmp>; a real save moves to
                        // extracted_save_<date>/<user>/<title>/<timestamp> <saveid>.
                        let tmp = app_dir().join(
                            req.opts.get("outdir").and_then(|v| v.as_str()).unwrap_or("tmp"),
                        );
                        let (is_save, title, user, save_id, timestamp) = parse_save_header(&out.output);
                        if is_save && !out.cancelled {
                            let dest = app_dir()
                                .join(format!("extracted_save_{}", local_stamp()))
                                .join(&user)
                                .join(&title);
                            let _ = fs::create_dir_all(&dest);
                            let _ = fs::rename(&tmp, dest.join(format!("{} {}", timestamp, save_id)));
                        } else if !is_save {
                            let _ = fs::remove_dir_all(&tmp);
                        }
                    }
                    Ok(out) => messages.extend(feature_messages(&req, input, &out)),
                    Err(e) => {
                        had_error = true;
                        messages.push(format!("{} failed {}\n{}\n", feature_verb(&feature), input, e));
                    }
                }
                // Switch Tools advances the bar once per finished file.
                let pct = ((((i + 1) as u64) * 100) / total) as u32;
                emit_progress(tx, pct, format!("State: {}/{} is running...", i + 1, total));
            }
            // Keep spawn/build errors visible instead of masking them.
            if feature == "extract-save" && !had_error {
                messages = if check_cancel() {
                    let tmp = app_dir().join(req.opts.get("outdir").and_then(|v| v.as_str()).unwrap_or("tmp"));
                    let _ = fs::remove_dir_all(tmp);
                    vec!["User canceled extraction\n".to_string()]
                } else {
                    vec!["Extraction finished\n".to_string()]
                };
            }
        }
        // One run over the whole selection (update joins base + updates in list.txt).
        "update-xci" | "update-nsp" | "xci-to-nsp" | "patch-nsp" | "nsp-to-xci" | "patch-xci"
        | "extract-fw" => {
            let total: u64 = req.inputs.iter().map(|i| file_size(i)).sum();
            // Switch Tools gates everything but extract-fw on free space.
            if feature == "extract-fw" {
                messages.extend(run_single(&exe, &req, &input0, &tx).0);
                emit_progress(tx, 100, "State: finished".to_string());
            } else if let Some(msg) = precheck_message(&feature, &input0, total) {
                messages.push(msg);
            } else {
                let (msgs, raw) = run_single(&exe, &req, &input0, &tx);
                let converted = msgs.iter().any(|m| m.starts_with("Converting finished"));
                messages.extend(msgs);
                // Switch Tools (script.au3:16876): "Split NSP file after converting" —
                // resolve the NSP named in the Summary and split it, optionally
                // straight to USB.
                if feature == "xci-to-nsp"
                    && converted
                    && req.opts.get("split").and_then(|v| v.as_bool()).unwrap_or(false)
                    && !check_cancel()
                {
                    if let Some(nsp) = converted_nsp(&raw, &input0) {
                        let dest = req.opts.get("dest").and_then(|v| v.as_str()).map(String::from);
                        messages.push(split_one(tx, &nsp.to_string_lossy(), dest, false, "1/1"));
                    }
                }
                emit_progress(tx, 100, "State: finished".to_string());
            }
        }
        // Switch Tools prefixes every outcome with "NRO forwarder ".
        "nro-forwarder" => messages.push(format!("NRO forwarder {}", nro_forwarder(&req, &exe, &tx))),
        other => messages.push(format!("Unknown feature: {}", other)),
    }

    // Switch Tools removes its squirrel work dir when the feature ends.
    let (sq_dir, _) = squirrel_paths();
    let _ = fs::remove_dir_all(&sq_dir);

    ToolRun { missing: false, tool: plan0.tool, command, messages }
}

// ---------- URL opener (forum / updates) ----------
