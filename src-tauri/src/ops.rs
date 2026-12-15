use crate::core::*;
use crate::nro::*;
use crate::runner::*;
use crate::tools::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

#[derive(Deserialize)]
pub struct Fat32Request {
    pub mountpoint: String,
    pub label: String,
}

pub fn fat32_format(req: Fat32Request) -> OpResult {
    let device = match device_for_mountpoint(&req.mountpoint) {
        Some(d) => d,
        None => {
            return OpResult {
                ok: false,
                messages: vec![format!(
                    "Formatting for {} aborted\nCouldn't find {} mounted\n",
                    req.label, req.mountpoint
                )],
            }
        }
    };

    // One polkit prompt: unmount first (exit 10 = busy), then format.
    let out = Command::new("pkexec")
        .arg("sh")
        .arg("-c")
        .arg("umount \"$1\" || exit 10; mkfs.vfat -F 32 \"$1\"")
        .arg("sh")
        .arg(&device)
        .output();

    let out = match out {
        Ok(o) => o,
        Err(e) => {
            return OpResult {
                ok: false,
                messages: vec![format!("Formatting for {} failed\n{}\n", req.label, e)],
            }
        }
    };
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    match out.status.code() {
        Some(0) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let mut messages = vec![format!("Formatting for {} finished\n", req.label)];
            if !stdout.is_empty() {
                messages.push(stdout + "\n");
            }
            OpResult { ok: true, messages }
        }
        Some(10) => OpResult {
            ok: false,
            messages: vec![format!(
                "Formatting for {} aborted\nCouldn't unmount {}\n{}\nClose all programs using it and try again.\n",
                req.label, device, stderr
            )],
        },
        _ => OpResult {
            ok: false,
            messages: vec![format!("Formatting for {} failed\n{}\n", req.label, stderr)],
        },
    }
}

// ---------- naming helpers (AutoIt StringReplace is case-insensitive) ----------

pub(crate) fn replace_ci(hay: &str, needle: &str, rep: &str) -> String {
    let hl = hay.to_lowercase();
    let nl = needle.to_lowercase();
    match hl.find(&nl) {
        Some(i) => format!("{}{}{}", &hay[..i], rep, &hay[i + nl.len()..]),
        None => hay.to_string(),
    }
}

// ---------- split ----------

#[derive(Deserialize)]
pub struct SplitRequest {
    /// Selected file(s). For XCI: the .xci files. For NSP: the .nsp files.
    pub inputs: Vec<String>,
    /// Destination directory (USB path, or Switch Tools' own dir when empty — Switch Tools: @ScriptDir).
    pub dest: Option<String>,
    /// XCI only: trim empty (0xFF) space from parts after the first.
    pub trim: bool,
}

#[derive(Serialize)]
pub struct OpResult {
    pub ok: bool,
    pub messages: Vec<String>,
}

pub(crate) fn chunk_is_empty_ff(chunk: &[u8]) -> bool {
    // Switch Tools: StringInStr($READDATA, "0xFFFFFFFFFFFFFFFFFFFF") — 10+ consecutive 0xFF bytes.
    let mut run = 0usize;
    for &b in chunk {
        if b == 0xFF {
            run += 1;
            if run >= 10 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

// Switch Tools: $SPLITCOUNTER = $SPLITBYTES / $READBYTES (integer division, 131071).
pub(crate) const CHUNKS_PER_PART: usize = (SPLIT_BYTES / READ_BYTES as u64) as usize;

#[derive(Deserialize)]
pub struct MergeRequest {
    /// The selected part file (`.xc0`, `.xci.00`, or a bare `00`).
    pub input: String,
    /// `xci` or `nsp` — decides the naming chain and output extension.
    pub kind: String,
}

pub(crate) fn cleanup_parts(parts: &[PathBuf]) {
    for p in parts {
        let _ = fs::remove_file(p);
    }
}

pub(crate) fn split_xci(
    tx: &ProgressTx,
    src: &Path,
    name: &str,
    dest_dir: &Path,
    size: u64,
    trim: bool,
    state_prefix: &str,
) -> String {
    // Switch Tools: StringReplace($XCIFILENAME, ".xci", "_splitted.xc") — case preserved, no space swap.
    let stem = replace_ci(name, ".xci", "_splitted.xc");
    let chunks_total = size.div_ceil(READ_BYTES as u64);
    let mut chunk_done: u64 = 0;

    let mut input = match File::open(src) {
        Ok(f) => f,
        Err(e) => return format!("Splitting for {} aborted\n{}\n", name, e),
    };

    let mut created: Vec<PathBuf> = Vec::new();
    let mut part_idx: u64 = 0;
    let mut canceled = false;

    'outer: loop {
        let part_path = dest_dir.join(format!("{}{}", stem, part_idx));
        let mut out = match File::create(&part_path) {
            Ok(f) => f,
            Err(e) => {
                cleanup_parts(&created);
                return format!("Splitting for {} aborted\n{}\n", name, e);
            }
        };
        created.push(part_path.clone());

        let mut eof = false;
        for _ in 0..CHUNKS_PER_PART {
            let mut buf = vec![0u8; READ_BYTES];
            let n = match input.read(&mut buf) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => n,
                Err(e) => {
                    cleanup_parts(&created);
                    return format!("Splitting for {} aborted\n{}\n", name, e);
                }
            };
            buf.truncate(n);
            chunk_done += 1;

            // Switch Tools trim: only parts after the first skip chunks holding 10+ consecutive 0xFF bytes.
            let write = !(trim && part_idx > 0 && chunk_is_empty_ff(&buf));
            if write {
                if let Err(e) = out.write_all(&buf) {
                    cleanup_parts(&created);
                    return format!("Splitting for {} aborted\n{}\n", name, e);
                }
            }

            let pct = ((chunk_done * 100) / chunks_total.max(1)) as u32;
            emit_progress(tx, pct, format!("State: {} is running... {}%", state_prefix, pct));
            if check_cancel() {
                canceled = true;
                break 'outer;
            }
        }
        drop(out);

        part_idx += 1;
        if canceled || eof {
            break;
        }
    }

    if canceled {
        cleanup_parts(&created);
        return format!("User canceled splitting for {}\n", name);
    }

    format!("Splitting for {} finished\nSplitted up to {} parts\n", name, part_idx)
}

pub(crate) fn split_nsp(
    tx: &ProgressTx,
    src: &Path,
    name: &str,
    dest_dir: &Path,
    size: u64,
    state_prefix: &str,
) -> String {
    // Switch Tools: NSP folder name swaps spaces for underscores, then ".nsp" -> "_splitted.nsp".
    let spaced = name.replace(' ', "_");
    let stem = replace_ci(&spaced, ".nsp", "_splitted.nsp");
    let folder = dest_dir.join(&stem);
    if folder.exists() {
        if let Err(e) = fs::remove_dir_all(&folder) {
            return format!("Splitting for {} aborted\n{}\n", name, e);
        }
    }
    if let Err(e) = fs::create_dir_all(&folder) {
        return format!("Splitting for {} aborted\n{}\n", name, e);
    }

    let chunks_total = size.div_ceil(READ_BYTES as u64);
    let mut chunk_done: u64 = 0;

    let mut input = match File::open(src) {
        Ok(f) => f,
        Err(e) => return format!("Splitting for {} aborted\n{}\n", name, e),
    };

    let mut part_idx: u64 = 0;
    let mut canceled = false;

    'outer: loop {
        // Switch Tools: "0" + count while < 10, bare count from 10 up.
        let part_name = if part_idx < 10 {
            format!("0{}", part_idx)
        } else {
            format!("{}", part_idx)
        };
        let part_path = folder.join(&part_name);
        let mut out = match File::create(&part_path) {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::remove_dir_all(&folder);
                return format!("Splitting for {} aborted\n{}\n", name, e);
            }
        };

        let mut eof = false;
        for _ in 0..CHUNKS_PER_PART {
            let mut buf = vec![0u8; READ_BYTES];
            let n = match input.read(&mut buf) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => n,
                Err(e) => {
                    let _ = fs::remove_dir_all(&folder);
                    return format!("Splitting for {} aborted\n{}\n", name, e);
                }
            };
            buf.truncate(n);
            chunk_done += 1;

            if let Err(e) = out.write_all(&buf) {
                let _ = fs::remove_dir_all(&folder);
                return format!("Splitting for {} aborted\n{}\n", name, e);
            }

            let pct = ((chunk_done * 100) / chunks_total.max(1)) as u32;
            emit_progress(tx, pct, format!("State: {} is running... {}%", state_prefix, pct));
            if check_cancel() {
                canceled = true;
                break 'outer;
            }
        }
        drop(out);

        part_idx += 1;
        if canceled || eof {
            break;
        }
    }

    if canceled {
        let _ = fs::remove_dir_all(&folder);
        return format!("User canceled splitting for {}\n", name);
    }

    format!("Splitting for {} finished\nSplitted up to {} parts\n", name, part_idx)
}

/// Per-file split core, shared by the split dialogs and split-after-convert.
pub(crate) fn split_one(
    tx: &ProgressTx,
    input: &str,
    dest: Option<String>,
    trim: bool,
    state_prefix: &str,
) -> String {
    let src = Path::new(input);
    let name: String = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = name.to_lowercase();
    let is_xci = lower.ends_with(".xci");
    let size = match fs::metadata(src) {
        Ok(m) => m.len(),
        Err(_) => return format!("Splitting for {} aborted\nCouldn't read file\n", name),
    };

    // Switch Tools: without USB the parts land in @ScriptDir, not next to the input.
    let dest_dir = dest.map(PathBuf::from).unwrap_or_else(app_dir);

    // Switch Tools free-space precheck: Round(size/1MB, 2) + 100 vs DriveSpaceFree.
    let needed_mb = ((size as f64 / 1_048_576.0) * 100.0).round() / 100.0 + MIN_FREE_MB as f64;
    let free_mb = free_space_mb(&dest_dir) as f64;
    if free_mb < needed_mb {
        return format!(
            "Splitting for {} aborted\nFree space is too low\nOnly {:.2}GB free\nNeeded min size: {}\n",
            name,
            free_mb / 1024.0,
            fmt_size(needed_mb)
        );
    }

    // Switch Tools: files smaller than 4GB are rejected.
    if size < SPLIT_BYTES {
        return format!(
            "Splitting for {} aborted\nFileSize is lower than 4GB - Size is: {}\n",
            name,
            fmt_size(size as f64 / 1_048_576.0)
        );
    }

    if is_xci {
        split_xci(tx, src, &name, &dest_dir, size, trim, state_prefix)
    } else {
        split_nsp(tx, src, &name, &dest_dir, size, state_prefix)
    }
}

pub fn split_files(tx: &ProgressTx, req: SplitRequest) -> OpResult {
    CANCELLED.store(false, Ordering::SeqCst);
    let mut messages = Vec::new();
    let total = req.inputs.len();

    for (i, input) in req.inputs.iter().enumerate() {
        messages.push(split_one(
            tx,
            input,
            req.dest.clone(),
            req.trim,
            &format!("{}/{}", i + 1, total),
        ));
        if check_cancel() {
            break;
        }
    }

    OpResult { ok: !messages.is_empty(), messages }
}

/// Existing outputs a split run would replace, so the GUI can ask before clobbering:
/// XCI → each part file already in the `<stem><index>` family; NSP → the parts folder.
pub fn split_conflicts(input: &str, dest: Option<&str>) -> Vec<String> {
    let src = Path::new(input);
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dest_dir = dest.map(PathBuf::from).unwrap_or_else(app_dir);
    if name.to_lowercase().ends_with(".xci") {
        let stem = replace_ci(&name, ".xci", "_splitted.xc");
        let mut found = Vec::new();
        for idx in 0.. {
            let p = dest_dir.join(format!("{}{}", stem, idx));
            if !p.is_file() {
                break;
            }
            found.push(p.display().to_string());
        }
        found
    } else {
        // Switch Tools: NSP parts land inside a `<name>_splitted.nsp` folder.
        let stem = replace_ci(&name.replace(' ', "_"), ".nsp", "_splitted.nsp");
        let folder = dest_dir.join(stem);
        folder.exists().then(|| vec![folder.display().to_string()]).unwrap_or_default()
    }
}

/// Switch Tools `_MERGEXCI` / `_MERGENSP`. Picks the part-naming scheme from the selected file, walks
/// consecutive parts, and streams them into one output.
///
/// Linux adaptation: Switch Tools writes the merged file to `@ScriptDir`; we write next to the parts
/// (the AppImage dir is not writable).
pub fn merge_files(tx: &ProgressTx, req: MergeRequest) -> OpResult {
    CANCELLED.store(false, Ordering::SeqCst);
    let first = PathBuf::from(&req.input);
    let dir = first.parent().unwrap_or(Path::new(".")).to_path_buf();
    let first_name: String = first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = first_name.to_lowercase();

    // Part naming scheme + display name, straight from Switch Tools' If/ElseIf chain.
    let (display, base, padded, out_dir): (String, String, bool, PathBuf) =
        if lower.contains("xc0") {
        // `.xc0` -> parts `X.xc1`, `X.xc2`, ... (no zero padding)
        let base = replace_ci(&first_name, ".xc0", ".xc");
        (first_name.clone(), base, false, dir.clone())
    } else if lower.contains("xci.00") {
        // `.xci.00` -> parts `X.xci.01` .. `X.xci.09`, then `.xci.10`, ...
        let base = replace_ci(&first_name, ".xci.00", ".xci.");
        (first_name.clone(), base, true, dir.clone())
    } else if first_name == "00" {
        // Bare `00` inside a folder -> parts `01`, `02`, ... ; display is the folder name.
        let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (folder, String::new(), true, dir.clone())
    } else {
        return OpResult {
            ok: false,
            messages: vec![format!(
                "Merging for {} aborted\nUnknown part naming (expected .xc0, .xci.00 or 00)\n",
                first_name
            )],
        };
    };

    let is_nsp = req.kind.eq_ignore_ascii_case("nsp");

    // Walk consecutive parts starting at 1. Switch Tools checks bare names in @WorkingDir for the `00`
    // scheme (a bug); we resolve next to the selected file instead.
    let mut parts: Vec<PathBuf> = vec![first.clone()];
    let mut idx: u64 = 1;
    loop {
        let candidate = if base.is_empty() {
            dir.join(part_name(idx, padded))
        } else {
            dir.join(format!("{}{}", base, if padded && idx < 10 {
                format!("0{}", idx)
            } else {
                idx.to_string()
            }))
        };
        if candidate.is_file() {
            parts.push(candidate);
            idx += 1;
        } else {
            break;
        }
    }

    // NSP parts live inside `<name>_splitted.nsp/`; the merged file belongs one level up,
    // where the original `.nsp` was.
    let out_dir = if is_nsp {
        dir.parent().unwrap_or(Path::new(".")).to_path_buf()
    } else {
        out_dir
    };

    let total_size: u64 = parts.iter().filter_map(|p| fs::metadata(p).ok()).map(|m| m.len()).sum();

    // Switch Tools free-space precheck against the output dir.
    let needed_mb = (total_size as f64 / 1_048_576.0).round() + MIN_FREE_MB as f64;
    let free_mb = free_space_mb(&out_dir) as f64;
    if free_mb < needed_mb {
        let msg = format!(
            "Merging for {} aborted\nFree space is too low\nOnly {:.2}GB free\nNeeded min size: {}\n",
            display,
            free_mb / 1024.0,
            fmt_size(needed_mb)
        );
        return OpResult { ok: false, messages: vec![msg] };
    }

    // Switch Tools does nothing (and says nothing) when only one part was found;
    // here the user gets told instead of staring at an empty log.
    if parts.len() < 2 {
        return OpResult {
            ok: false,
            messages: vec![format!(
                "Merging for {} aborted\nOnly one part found - nothing to merge\n",
                display
            )],
        };
    }

    let (out_name, display) = merge_names(&display, &first_name, &dir, is_nsp);

    let out_path = out_dir.join(&out_name);
    if out_path.exists() {
        let _ = fs::remove_file(&out_path);
    }

    let mut writer = match File::create(&out_path) {
        Ok(f) => f,
        Err(e) => return OpResult {
            ok: false,
            messages: vec![format!("Merging for {} aborted\n{}\n", display, e)],
        },
    };

    let chunks_total = total_size.div_ceil(READ_BYTES as u64);
    let mut chunk_done: u64 = 0;
    let mut canceled = false;

    'outer: for part in &parts {
        let mut input = match File::open(part) {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::remove_file(&out_path);
                return OpResult {
                    ok: false,
                    messages: vec![format!("Merging for {} aborted\n{}\n", display, e)],
                };
            }
        };
        loop {
            let mut buf = vec![0u8; READ_BYTES];
            let n = match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = fs::remove_file(&out_path);
                    return OpResult {
                        ok: false,
                        messages: vec![format!("Merging for {} aborted\n{}\n", display, e)],
                    };
                }
            };
            chunk_done += 1;
            if let Err(e) = writer.write_all(&buf[..n]) {
                let _ = fs::remove_file(&out_path);
                return OpResult {
                    ok: false,
                    messages: vec![format!("Merging for {} aborted\n{}\n", display, e)],
                };
            }
            let pct = ((chunk_done * 100) / chunks_total.max(1)) as u32;
            emit_progress(tx, pct, format!("State: is running... {}%", pct));
            if check_cancel() {
                canceled = true;
                break 'outer;
            }
        }
    }
    drop(writer);

    if canceled {
        let _ = fs::remove_file(&out_path);
        return OpResult {
            ok: false,
            messages: vec![format!("User canceled merging for {}\n", display)],
        };
    }

    let msg = format!("Merging for {} finished\nMerged {} parts\n", display, parts.len());
    OpResult { ok: true, messages: vec![msg] }
}

/// Switch Tools merge output naming, shared by `merge_files` and the GUI's
/// overwrite pre-check (`merge_output_path`).
pub(crate) fn merge_names(display: &str, first_name: &str, dir: &Path, is_nsp: bool) -> (String, String) {
    let out_name = if is_nsp {
        let n = replace_ci(display, ".nsp", "_merged.nsp");
        let n = n.replace("splitted_", "");
        if !n.to_lowercase().contains(".nsp") {
            format!("{}_merged.nsp", n)
        } else {
            n
        }
    } else {
        let n = replace_ci(first_name, ".xc0", "_merged.xci");
        let n = replace_ci(&n, ".xci.00", "_merged.xci");
        let n = replace_ci(&n, ".xci", "_merged.xci");
        n.replace("_merged_merged", "_merged")
    };
    // The NSP merge is named after — and written one level above — the parts folder.
    let display = if is_nsp {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| display.to_string())
    } else {
        first_name.to_string()
    };
    (out_name, display)
}

/// Would-be output of a merge of `input` (parts walk not run) — drives the GUI
/// overwrite confirm. Mirrors `merge_files`'s output path.
pub fn merge_output_path(input: &str, kind: &str) -> Option<PathBuf> {
    let first = PathBuf::from(input);
    let dir = first.parent()?.to_path_buf();
    let first_name = first.file_name().map(|n| n.to_string_lossy().into_owned())?;
    let lower = first_name.to_lowercase();
    let is_nsp = kind.eq_ignore_ascii_case("nsp");
    // Display name as the scheme chain in `merge_files` sets it:
    // file name for the .xc0/.xci.00 schemes, folder name for the bare `00`.
    let display = if lower.contains("xc0") || lower.contains("xci.00") {
        first_name.clone()
    } else {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(first_name.clone())
    };
    let out_dir = if is_nsp { dir.parent().unwrap_or(Path::new(".")) } else { dir.as_path() };
    let (out_name, _) = merge_names(&display, &first_name, &dir, is_nsp);
    Some(out_dir.join(out_name))
}

pub(crate) fn part_name(idx: u64, padded: bool) -> String {
    if padded && idx < 10 {
        format!("0{}", idx)
    } else {
        idx.to_string()
    }
}
