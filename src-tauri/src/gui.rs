//! egui GUI — single-window app: sidebar navigation + form area + live output log.
//! Rewrite: tools are data (see `DEFS`), forms render from the definition, and
//! destructive/overwrite confirmations share one modal. Backend lives in
//! `core`, `tools`, `runner`, `ops` and `nro` (see lib.rs).

use crate::{
    app_log, app_log_reset, fat32_format, generate_titleid, info_text, keys_status, load_config,
    merge_files, merge_output_path, op_cancel, save_config, split_conflicts, split_files,
    tool_run, usb_devices, Config, Fat32Request, MergeRequest, OpResult, ProgressTx,
    SplitRequest, ToolRequest, ToolRun, UsbDevice,
};
use eframe::egui;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TITLE: &str = concat!("Switch Tools v", env!("CARGO_PKG_VERSION"));
const LEVELS: [&str; 4] = ["FAST", "INTERMEDIATE", "AVERAGE", "HARD"];
/// Cyan from the Switch Tools logo — app accent (selection, links, primary buttons).
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x2A, 0xB8, 0xD8);
/// Secondary text — readable on the dark theme (much brighter than `weak()`).
const MUTED: egui::Color32 = egui::Color32::from_rgb(195, 202, 212);
const CARD_STROKE: egui::Color32 = egui::Color32::from_rgb(66, 70, 76);
const ROW_BG: egui::Color32 = egui::Color32::from_rgb(26, 28, 32);
const OK_GREEN: egui::Color32 = egui::Color32::from_rgb(0x7C, 0xBD, 0x7C);

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([760.0, 520.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../icons/sak-icon.rgba").to_vec(),
                width: 128,
                height: 128,
            }),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|cc| Ok(Box::new(Sak::new(cc.egui_ctx.clone())))),
    )
}

// ---------- state ----------

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    XciSplit,
    XciMerge,
    UpdateXci,
    UpdateNsp,
    XciToNsp,
    PatchNsp,
    PatchXci,
    NspToXci,
    ExtractFw,
    NspSplit,
    NspMerge,
    CompressXci,
    CompressNsp,
    DecompressXcz,
    DecompressNsz,
    ExtractSave,
    Fat32,
    Nro,
}

/// Which file slot a file card writes to.
#[derive(Clone, Copy)]
enum Slot {
    Main,
    Updates,
}

/// How a tool's form is rendered and what running it dispatches.
#[derive(Clone, Copy)]
enum Kind {
    /// One input file, backend feature in `ToolDef::feature`.
    Simple,
    Split { is_xci: bool },
    Merge { is_xci: bool },
    Update { is_xci: bool },
    XciToNsp,
    Compress { is_xci: bool },
    Decompress { is_xcz: bool },
    ExtractFw,
    ExtractSave,
    Fat32,
    Nro,
}

struct ToolDef {
    tool: Tool,
    label: &'static str,
    group: &'static str,
    desc: &'static str,
    filter_name: &'static str,
    exts: &'static [&'static str],
    multiple: bool,
    /// Backend feature id for `Kind::Simple` ("" otherwise).
    feature: &'static str,
    /// Binary whose keys the feature needs; selecting without keys explains why.
    gate_tool: Option<&'static str>,
    kind: Kind,
}

const DEFS: &[ToolDef] = &[
    ToolDef { tool: Tool::PatchXci, label: "Patch XCI", group: "XCI", desc: "Patches an XCI to run on lower firmware.", filter_name: "XCI", exts: &["xci"], multiple: false, feature: "patch-xci", gate_tool: Some("squirrel"), kind: Kind::Simple },
    ToolDef { tool: Tool::XciSplit, label: "XCI split", group: "XCI", desc: "Splits an XCI into parts below 4 GiB (FAT32 limit).", filter_name: "XCI", exts: &["xci"], multiple: true, feature: "", gate_tool: None, kind: Kind::Split { is_xci: true } },
    ToolDef { tool: Tool::XciMerge, label: "XCI merge", group: "XCI", desc: "Merges the split parts back into one file.", filter_name: "Parts", exts: &["xc0", "00"], multiple: false, feature: "", gate_tool: None, kind: Kind::Merge { is_xci: true } },
    ToolDef { tool: Tool::UpdateXci, label: "Update XCI", group: "XCI", desc: "Applies update and/or DLC NSPs onto a base file.", filter_name: "XCI", exts: &["xci"], multiple: false, feature: "", gate_tool: None, kind: Kind::Update { is_xci: true } },
    ToolDef { tool: Tool::XciToNsp, label: "XCI to NSP", group: "XCI", desc: "Converts an XCI into an NSP file.", filter_name: "XCI", exts: &["xci"], multiple: false, feature: "", gate_tool: Some("4nxci"), kind: Kind::XciToNsp },
    ToolDef { tool: Tool::CompressXci, label: "XCI to XCZ", group: "XCI", desc: "Compresses XCI files to XCZ.", filter_name: "XCI", exts: &["xci"], multiple: true, feature: "", gate_tool: Some("squirrel"), kind: Kind::Compress { is_xci: true } },
    ToolDef { tool: Tool::DecompressXcz, label: "XCZ to XCI", group: "XCI", desc: "Decompresses XCZ files back to XCI.", filter_name: "XCZ", exts: &["xcz"], multiple: true, feature: "", gate_tool: Some("squirrel"), kind: Kind::Decompress { is_xcz: true } },
    ToolDef { tool: Tool::ExtractFw, label: "Extract FW", group: "XCI", desc: "Extracts the firmware update from an XCI file.", filter_name: "XCI", exts: &["xci"], multiple: false, feature: "", gate_tool: Some("hactool"), kind: Kind::ExtractFw },
    ToolDef { tool: Tool::PatchNsp, label: "Patch NSP", group: "NSP", desc: "Patches an NSP to run on lower firmware.", filter_name: "NSP", exts: &["nsp"], multiple: false, feature: "patch-nsp", gate_tool: Some("renxpack"), kind: Kind::Simple },
    ToolDef { tool: Tool::NspSplit, label: "NSP split", group: "NSP", desc: "Splits an NSP into parts below 4 GiB (FAT32 limit).", filter_name: "NSP", exts: &["nsp"], multiple: true, feature: "", gate_tool: None, kind: Kind::Split { is_xci: false } },
    ToolDef { tool: Tool::NspMerge, label: "NSP merge", group: "NSP", desc: "Merges the split parts back into one file.", filter_name: "Parts", exts: &["00"], multiple: false, feature: "", gate_tool: None, kind: Kind::Merge { is_xci: false } },
    ToolDef { tool: Tool::UpdateNsp, label: "Update NSP", group: "NSP", desc: "Applies update and/or DLC onto a base NSP.", filter_name: "NSP", exts: &["nsp"], multiple: false, feature: "", gate_tool: None, kind: Kind::Update { is_xci: false } },
    ToolDef { tool: Tool::NspToXci, label: "NSP to XCI", group: "NSP", desc: "Converts an NSP into an XCI file.", filter_name: "NSP", exts: &["nsp"], multiple: false, feature: "nsp-to-xci", gate_tool: Some("squirrel"), kind: Kind::Simple },
    ToolDef { tool: Tool::CompressNsp, label: "NSP to NSZ", group: "NSP", desc: "Compresses NSP files to NSZ.", filter_name: "NSP", exts: &["nsp"], multiple: true, feature: "", gate_tool: Some("squirrel"), kind: Kind::Compress { is_xci: false } },
    ToolDef { tool: Tool::DecompressNsz, label: "NSZ to NSP", group: "NSP", desc: "Decompresses NSZ files back to NSP.", filter_name: "NSZ", exts: &["nsz"], multiple: true, feature: "", gate_tool: Some("squirrel"), kind: Kind::Decompress { is_xcz: false } },
    ToolDef { tool: Tool::Fat32, label: "Fat32 Format", group: "MISC", desc: "Formats a USB device to FAT32 (all sizes). ERASES ALL DATA on it.", filter_name: "", exts: &[], multiple: false, feature: "", gate_tool: None, kind: Kind::Fat32 },
    ToolDef { tool: Tool::ExtractSave, label: "Extract Save", group: "MISC", desc: "Extracts savegames from an eMMC / User partition dump (into tmpout/).", filter_name: "Save", exts: &["sav", "bin", "dat"], multiple: true, feature: "", gate_tool: Some("hactool"), kind: Kind::ExtractSave },
    ToolDef { tool: Tool::Nro, label: "NRO forwarder", group: "MISC", desc: "Creates a forwarder NSP that boots an NRO (homebrew or RetroArch core).", filter_name: "JPG", exts: &["jpg", "jpeg"], multiple: false, feature: "", gate_tool: Some("hacbrewpack"), kind: Kind::Nro },
];

fn def_of(t: Tool) -> &'static ToolDef {
    DEFS.iter().find(|d| d.tool == t).expect("tool in DEFS")
}

#[derive(Default)]
struct Form {
    files: Vec<String>,
    updates: Vec<String>,
    usb_on: bool,
    usb_sel: usize,
    path_sel: usize,
    trim: bool,
    split_chk: bool,
    level_sel: usize,
    fmt_sel: usize,
    // NRO forwarder
    appname: String,
    titleid: String,
    author: String,
    version: String,
    icon: Option<String>,
    shots: bool,
    video: bool,
    nologo: bool,
    core: Option<bool>,
    nro_path: String,
    rom_path: String,
}

impl Form {
    /// Fields that outlive tool switches, seeded from the saved config.
    /// First-ever launch (`fresh`) starts compression at Switch Tools' INTERMEDIATE.
    fn for_cfg(cfg: &Config, fresh: bool) -> Form {
        let mut f = Form::default();
        f.usb_on = cfg.usb_on;
        f.usb_sel = cfg.usb_sel;
        f.path_sel = cfg.path_sel;
        f.trim = cfg.trim;
        f.split_chk = cfg.split_chk;
        f.level_sel = if fresh { 2 } else { cfg.level_sel.min(3) };
        f
    }
}

enum Job {
    Tool(ToolRun),
    Op(OpResult),
}

/// Where a file drop landed this frame (registered by each `files_card`).
struct DropZone {
    rect: egui::Rect,
    slot: Slot,
    multiple: bool,
    exts: Vec<String>,
}

/// One runnable action, armed by the current form each frame (button or Enter).
enum Pending {
    Tool { feature: String, inputs: Vec<String>, opts: serde_json::Value },
    Split(SplitRequest),
    Merge(MergeRequest),
    Fat32(Fat32Request),
}

struct Confirm {
    title: String,
    body: Vec<String>,
    pending: Pending,
}

struct Worker {
    done: mpsc::Receiver<Job>,
}

struct Sak {
    sel: Tool,
    form: Form,
    worker: Option<Worker>,
    prog_rx: Option<mpsc::Receiver<(u32, String)>>,
    pct: u32,
    state_text: String,
    started: Option<Instant>,
    msgbox: Option<(String, String)>,
    confirm: Option<Confirm>,
    /// Action the visible form would run right now (for Enter / the run button).
    armed: Option<(Pending, Vec<String>)>,
    usb: Vec<UsbDevice>,
    run_title: String,
    log: Vec<String>,
    logo: Option<egui::TextureHandle>,
    cfg: Config,
    cfg_fresh: bool,
    drop_zones: Vec<DropZone>,
}

impl Sak {
    fn new(ctx: egui::Context) -> Self {
        apply_theme(&ctx);
        // Use Inter (variable weight) as the proportional family — modern sans.
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "inter".to_owned(),
            egui::FontData::from_owned(include_bytes!("../fonts/Inter-Regular.ttf").to_vec()).into(),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "inter".to_owned());
        ctx.set_fonts(fonts);
        let logo = image::load_from_memory(include_bytes!("../icons/icon.png")).ok().map(|img| {
            let size = [img.width() as usize, img.height() as usize];
            let rgba = img.to_rgba8();
            ctx.load_texture(
                "header-logo",
                egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
                egui::TextureOptions::default(),
            )
        });
        let saved = load_config();
        let cfg = saved.clone().unwrap_or_default();
        Sak {
            sel: Tool::XciSplit,
            form: Form::for_cfg(&cfg, saved.is_none()),
            worker: None,
            prog_rx: None,
            pct: 0,
            state_text: String::new(),
            started: None,
            msgbox: None,
            confirm: None,
            armed: None,
            usb: Vec::new(),
            run_title: String::new(),
            log: Vec::new(),
            logo,
            cfg,
            cfg_fresh: saved.is_none(),
            drop_zones: Vec::new(),
        }
    }

    // ---------- jobs ----------

    fn attach(&mut self, done: mpsc::Receiver<Job>, prog: mpsc::Receiver<(u32, String)>) {
        self.worker = Some(Worker { done });
        self.prog_rx = Some(prog);
        self.pct = 0;
        self.state_text.clear();
        self.started = Some(Instant::now());
    }

    fn spawn_tool(&mut self, feature: &str, inputs: Vec<String>, opts: serde_json::Value) {
        let (ptx, prx) = mpsc::channel();
        let (dtx, drx) = mpsc::channel();
        let feature = feature.to_string();
        std::thread::spawn(move || {
            let req = ToolRequest { feature, inputs, opts };
            let _ = dtx.send(Job::Tool(tool_run(&ptx, req)));
        });
        self.attach(drx, prx);
    }

    fn spawn_op<F>(&mut self, op: F)
    where
        F: FnOnce(&ProgressTx) -> OpResult + Send + 'static,
    {
        let (ptx, prx) = mpsc::channel();
        let (dtx, drx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = dtx.send(Job::Op(op(&ptx)));
        });
        self.attach(drx, prx);
    }

    fn start(&mut self, feature: &str, inputs: Vec<String>, opts: serde_json::Value) {
        self.run_title = feature.to_string();
        self.log.clear();
        app_log_reset();
        app_log(&format!("=== {} started, {} input(s)", feature, inputs.len()));
        self.spawn_tool(feature, inputs, opts);
    }

    fn start_split(&mut self, req: SplitRequest, title: &str) {
        self.run_title = title.to_string();
        self.log.clear();
        app_log_reset();
        app_log(&format!("=== {} started, inputs: {}", title, req.inputs.join(", ")));
        self.spawn_op(move |tx| split_files(tx, req));
    }

    fn start_merge(&mut self, req: MergeRequest, title: &str) {
        self.run_title = title.to_string();
        self.log.clear();
        app_log_reset();
        app_log(&format!("=== {} started, input: {} ({})", title, req.input, req.kind));
        self.spawn_op(move |tx| merge_files(tx, req));
    }

    /// Run `pending` now, or open the shared confirm modal when outputs collide.
    fn try_run(&mut self, pending: Pending, conflicts: Vec<String>) {
        if self.worker.is_some() {
            return;
        }
        if !conflicts.is_empty() {
            self.confirm = Some(Confirm {
                title: def_of(self.sel).label.to_string(),
                body: conflicts,
                pending,
            });
            return;
        }
        self.execute(pending);
    }

    fn execute(&mut self, pending: Pending) {
        match pending {
            Pending::Tool { feature, inputs, opts } => self.start(&feature, inputs, opts),
            Pending::Split(req) => {
                let title = format!("{} splitting...", if req.inputs.first().map(|f| f.to_lowercase().ends_with(".xci")).unwrap_or(false) { "XCI" } else { "NSP" });
                self.start_split(req, &title);
            }
            Pending::Merge(req) => {
                let title = format!("{} merging...", if req.kind == "xci" { "XCI" } else { "NSP" });
                self.start_merge(req, &title);
            }
            Pending::Fat32(req) => {
                app_log_reset();
                app_log(&format!(
                    "=== fat32-format started on {} (label: {})",
                    req.mountpoint, req.label
                ));
                self.log.clear();
                self.run_title = "fat32-format".to_string();
                self.spawn_op(move |_tx| fat32_format(req));
            }
        }
    }

    fn drain(&mut self) {
        let mut last = None;
        if let Some(w) = &self.worker {
            while let Ok(job) = w.done.try_recv() {
                last = Some(job);
            }
        }
        if let Some(rx) = &self.prog_rx {
            while let Ok((pct, state)) = rx.try_recv() {
                if let Some(line) = state.strip_prefix("LOG: ") {
                    let line = line.trim();
                    if !line.is_empty() {
                        self.log.push(line.to_string());
                    }
                    continue;
                }
                if !state.is_empty() {
                    self.pct = pct;
                    self.state_text = state;
                } else if pct > 0 {
                    self.pct = pct;
                }
            }
        }
        if let Some(job) = last {
            self.on_done(job);
        }
    }

    fn on_done(&mut self, job: Job) {
        let elapsed = self.started.map(|s| fmt_elapsed(s.elapsed())).unwrap_or_default();
        self.worker = None;
        self.prog_rx = None;
        // Status returns to "Ready" instead of keeping the last "...running... 100%".
        self.pct = 0;
        self.state_text.clear();
        let (messages, missing, tool, command) = match job {
            Job::Tool(r) => (r.messages, r.missing, r.tool, r.command),
            Job::Op(r) => (r.messages, false, String::new(), String::new()),
        };
        if missing {
            app_log(&format!("MISSING bin/{}; command ready: {}", tool, command));
            self.msgbox = Some((
                if self.run_title.is_empty() {
                    "Command ready".to_string()
                } else {
                    self.run_title.clone()
                },
                format!(
                    "This tool is not installed yet.\n\nCommand that will run:\n\n{}\n\nPlace the Linux build of {} in the bin folder to enable this feature.",
                    command, tool
                ),
            ));
            return;
        }
        for m in &messages {
            for line in m.lines() {
                app_log(line);
            }
        }
        app_log(&format!(
            "FINISHED {}{} Needed time {}.",
            self.run_title,
            if messages.is_empty() { "" } else { ": " },
            elapsed
        ));
        self.log.extend(messages);
        self.log.push(format!("Needed time {}.", elapsed));
    }

    // ---------- navigation ----------

    fn select(&mut self, t: Tool) {
        let def = def_of(t);
        if let Some(tool) = def.gate_tool {
            if !keys_status().found {
                self.msgbox = Some((
                    format!("{} - keys.dat/prod.keys missing", tool),
                    "Place your keys.dat or prod.keys inside the bin folder to use this feature!"
                        .to_string(),
                ));
                return;
            }
        }
        self.sel = t;
        self.form = Form::for_cfg(&self.cfg, self.cfg_fresh);
        match t {
            Tool::Nro => {
                self.form.appname = "TITLE NAME".into();
                self.form.author = "AUTHOR".into();
                self.form.version = "1.0".into();
                self.form.nro_path = "/switch/App-Dir/App.nro".into();
                self.form.rom_path = "/retroarch/roms/ROMNAME.extension".into();
                self.form.titleid = generate_titleid();
            }
            Tool::Fat32 => self.refresh_usb(),
            _ => {}
        }
        self.log.clear();
        self.pct = 0;
        self.state_text.clear();
    }

    fn refresh_usb(&mut self) {
        self.usb = usb_devices();
    }

    /// Persist the user's split/compress choices to switchtools.json.
    fn remember(&mut self) {
        self.cfg = Config {
            usb_on: self.form.usb_on,
            usb_sel: self.form.usb_sel,
            path_sel: self.form.path_sel,
            trim: self.form.trim,
            split_chk: self.form.split_chk,
            level_sel: self.form.level_sel,
        };
        save_config(&self.cfg);
    }

    /// Route files dropped onto a file card (hit-tested against this frame's zones).
    fn handle_drop(&mut self, ctx: &egui::Context) {
        if self.msgbox.is_some() || self.confirm.is_some() || self.drop_zones.is_empty() {
            return;
        }
        let (dropped, pos) = ctx.input(|i| (i.raw.dropped_files.clone(), i.pointer.latest_pos()));
        let Some(pos) = pos.filter(|_| !dropped.is_empty()) else {
            return;
        };
        let Some(zone) = self.drop_zones.iter().rev().find(|z| z.rect.contains(pos)) else {
            return;
        };
        let exts = zone.exts.clone();
        let files: Vec<String> = dropped
            .iter()
            .filter_map(|df| df.path.as_ref())
            .filter(|p| {
                Path::new(p)
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(&e)))
            })
            .map(|p| p.display().to_string())
            .collect();
        if files.is_empty() {
            return;
        }
        let target = if zone.multiple { files } else { vec![files[0].clone()] };
        match zone.slot {
            Slot::Main => self.form.files = target,
            Slot::Updates => self.form.updates = target,
        }
    }

    /// Switch Tools's USB destination: mountpoint + selected SD path (`SD root` = none).
    fn usb_dest(&self, paths: &[&str]) -> Option<String> {
        if !self.form.usb_on {
            return None;
        }
        let dev = self.usb.get(self.form.usb_sel)?;
        let sub = paths[self.form.path_sel.min(paths.len() - 1)];
        if sub == "SD root" {
            Some(dev.mountpoint.clone())
        } else {
            Some(format!("{}/{}", dev.mountpoint, sub.replace('\\', "/")))
        }
    }

    fn usb_items(&self) -> Vec<String> {
        if self.usb.is_empty() {
            return vec!["(no devices)".to_string()];
        }
        self.usb
            .iter()
            .map(|d| format!("{} ({:.1}GB)", d.label, d.free_mb as f64 / 1024.0))
            .collect()
    }

    /// Outputs the step would write next to each input, with the same base name.
    fn output_conflicts(&self, out_ext: &str) -> Vec<String> {
        self.form
            .files
            .iter()
            .filter_map(|f| {
                let out = Path::new(f).with_extension(out_ext);
                out.exists().then(|| out.display().to_string())
            })
            .collect()
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut s = (*ctx.style()).clone();
    s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    s.spacing.button_padding = egui::vec2(10.0, 3.0);
    let v = &mut s.visuals;
    v.panel_fill = egui::Color32::from_rgb(32, 34, 39);
    v.window_fill = egui::Color32::from_rgb(38, 40, 45);
    v.faint_bg_color = egui::Color32::from_rgb(48, 50, 56);
    v.window_corner_radius = egui::CornerRadius::same(12);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        w.corner_radius = egui::CornerRadius::same(6);
    }
    v.widgets.inactive.bg_fill = egui::Color32::from_rgb(44, 48, 54);
    v.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(44, 48, 54);
    v.widgets.hovered.bg_fill = egui::Color32::from_rgb(78, 86, 96);
    v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(78, 86, 96);
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.weak_bg_fill = ACCENT;
    v.override_text_color = Some(egui::Color32::from_rgb(248, 250, 252));
    v.widgets.inactive.fg_stroke.color = egui::Color32::from_rgb(240, 244, 248);
    v.widgets.hovered.fg_stroke.color = egui::Color32::from_rgb(248, 252, 255);
    v.widgets.active.fg_stroke.color = egui::Color32::from_rgb(255, 255, 255);
    v.selection.bg_fill = ACCENT;
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = egui::Color32::from_rgb(0xE2, 0x7A, 0x66);
    v.faint_bg_color = egui::Color32::from_rgb(58, 62, 70);
    ctx.set_style(s);
}

// ---------- app shell ----------

impl eframe::App for Sak {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain();
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // Keyboard: Ctrl+O picks files for the current tool, Enter runs, Esc cancels.
        let keys = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
                i.modifiers.ctrl && i.key_pressed(egui::Key::O),
            )
        });
        if self.worker.is_some() && keys.1 {
            op_cancel();
        }
        if keys.2 && self.worker.is_none() && self.msgbox.is_none() && self.confirm.is_none() {
            let def = def_of(self.sel);
            if !def.exts.is_empty() {
                let files = pick((def.filter_name, def.exts), def.multiple);
                if !files.is_empty() {
                    self.form.files = files;
                }
            }
        }

        let blocked = self.msgbox.is_some() || self.confirm.is_some();
        self.drop_zones.clear();
        self.armed = None;

        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(40, 43, 48))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                self.header(ui);
            });

        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(40, 43, 48))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                self.status(ui);
            });

        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(200.0)
            .frame(
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(36, 39, 44))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                self.nav(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            if blocked {
                ui.disable();
            }
            let target = ui.available_height();
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.content(ui, target);
            });
        });

        if keys.0 && self.worker.is_none() && !blocked {
            if let Some((pending, conflicts)) = self.armed.take() {
                self.try_run(pending, conflicts);
            }
        }

        self.handle_drop(ctx);
        self.show_msgbox(ctx);
        self.show_confirm(ctx);
    }
}

impl Sak {
    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(36.0, 36.0)));
            }
            ui.label(egui::RichText::new("Switch Tools").size(20.0).strong().color(ACCENT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).color(MUTED).size(13.0));
                let keys = keys_status();
                if keys.found {
                    ui.label(egui::RichText::new("● prod.keys OK").color(OK_GREEN).size(13.0))
                        .on_hover_text(keys.path.unwrap_or_default());
                } else {
                    ui.label(egui::RichText::new("● prod.keys missing").color(ui.visuals().warn_fg_color).size(13.0))
                        .on_hover_text("Place keys.dat or prod.keys in the bin folder");
                }
            });
        });
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_height();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height((avail - 66.0).max(120.0))
            .show(ui, |ui| {
                for group in ["XCI", "NSP", "MISC"] {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(group).small().strong().color(ACCENT));
                    ui.add_space(2.0);
                    for def in DEFS.iter().filter(|d| d.group == group) {
                        let selected = self.sel == def.tool;
                        let resp = ui.add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::selectable(selected, def.label),
                        );
                        if resp.clicked() && !selected {
                            self.select(def.tool);
                        }
                    }
                }
            });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        if ui.small_button("Info").on_hover_text("Sobre o Switch Tools").clicked() {
            self.msgbox = Some(("Info".to_string(), info_text()));
        }
        ui.label(egui::RichText::new("Switch Tools by luciano").size(10.0).color(MUTED));
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let running = self.worker.is_some();
            ui.add_enabled(
                running,
                egui::ProgressBar::new(self.pct as f32 / 100.0)
                    .desired_width(320.0)
                    .show_percentage(),
            );
            let text = if self.state_text.is_empty() {
                format!("Ready — {}", def_of(self.sel).label)
            } else if running {
                match self.started {
                    Some(s) => format!("{} ({})", self.state_text, fmt_elapsed(s.elapsed())),
                    None => self.state_text.clone(),
                }
            } else {
                self.state_text.clone()
            };
            ui.label(egui::RichText::new(text).monospace().color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if running && ui.button("Cancel").on_hover_text("Cancel the running operation (Esc)").clicked()
                {
                    op_cancel();
                }
            });
        });
    }

    /// Dimmed modal with monospace body — shared by info and missing-tool notices.
    fn show_msgbox(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = self.msgbox.clone() else { return };
        let rect = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("msgbox-dim"),
        ));
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(78));
        let mut close = false;
        egui::Window::new(title)
            .id(egui::Id::new("msgbox"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                egui::Frame::NONE
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .stroke(egui::Stroke::new(1.0_f32, CARD_STROKE))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).monospace().size(13.0))
                                .wrap(),
                        );
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.vertical_centered(|ui| {
                            if ui
                                .add_sized([120.0, 30.0], egui::Button::new(egui::RichText::new("OK").strong().color(egui::Color32::WHITE)).fill(ACCENT))
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    });
            });
        if close {
            self.msgbox = None;
        }
    }

    /// The one confirm modal: overwrite collisions and destructive actions.
    fn show_confirm(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        let title = confirm.title.clone();
        let body = confirm.body.clone();
        let rect = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("confirm-dim"),
        ));
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(78));
        let mut decision: Option<bool> = None;
        egui::Window::new(title)
            .id(egui::Id::new("confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                egui::Frame::NONE
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .stroke(egui::Stroke::new(1.0_f32, CARD_STROKE))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Output already exists and will be overwritten:",
                        );
                        ui.add_space(4.0);
                        for line in &body {
                            ui.monospace(line);
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_sized([170.0, 30.0], egui::Button::new(egui::RichText::new("Overwrite and continue").strong().color(egui::Color32::WHITE)).fill(ACCENT))
                                .clicked()
                            {
                                decision = Some(true);
                            }
                            if ui.add_sized([110.0, 30.0], egui::Button::new("Cancel")).clicked() {
                                decision = Some(false);
                            }
                        });
                    });
            });
        match decision {
            Some(true) => {
                let c = self.confirm.take().expect("confirm present");
                self.execute(c.pending);
            }
            Some(false) => {
                self.confirm = None;
            }
            None => {}
        }
    }

    // ---------- content ----------

    fn content(&mut self, ui: &mut egui::Ui, target_h: f32) {
        ui.add_space(12.0);
        let avail0 = ui.available_size_before_wrap().y;
        let def = def_of(self.sel);
        self.title(ui, def.label, def.desc);
        match def.kind {
            Kind::Simple => {
                let feature = def.feature.to_string();
                let label = def.label.to_string();
                self.files_card(ui, "Input file", (def.filter_name, def.exts), false, Slot::Main);
                self.arm_tool_run(ui, &label, feature, !self.form.files.is_empty(), Vec::new());
            }
            Kind::Split { is_xci } => self.split_form(ui, is_xci),
            Kind::Merge { is_xci } => self.merge_form(ui, is_xci),
            Kind::Update { is_xci } => self.update_form(ui, is_xci),
            Kind::XciToNsp => self.xci_to_nsp_form(ui),
            Kind::Compress { is_xci } => self.compress_form(ui, is_xci),
            Kind::Decompress { is_xcz } => self.decompress_form(ui, is_xcz),
            Kind::ExtractFw => {
                self.files_card(ui, "Input XCI", ("XCI", &["xci"][..]), false, Slot::Main);
                self.arm_tool_run(ui, "Extract firmware", "extract-fw".to_string(), !self.form.files.is_empty(), Vec::new());
            }
            Kind::ExtractSave => {
                self.files_card(ui, "Save files", ("Save", &["sav", "bin", "dat"][..]), true, Slot::Main);
                let opts = serde_json::json!({ "outdir": "tmpout" });
                let pending = Pending::Tool {
                    feature: "extract-save".to_string(),
                    inputs: self.form.files.clone(),
                    opts,
                };
                self.run_row(ui, "Extract saves", !self.form.files.is_empty(), pending, Vec::new());
            }
            Kind::Fat32 => self.fat32_form(ui),
            Kind::Nro => self.nro_form(ui),
        }
        let form_h = avail0 - ui.available_size_before_wrap().y;
        ui.add_space(10.0);
        let log_h = (target_h - form_h - 36.0).max(150.0);
        self.log_card(ui, log_h);
        ui.add_space(12.0);
    }

    fn title(&self, ui: &mut egui::Ui, name: &str, desc: &str) {
        egui::Frame::NONE
            .fill(ACCENT.gamma_multiply(0.16))
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(def_of(self.sel).group).size(11.0).strong().color(ACCENT),
                );
            });
        ui.add_space(6.0);
        ui.label(egui::RichText::new(name).size(23.0).strong());
        ui.label(egui::RichText::new(desc).size(14.0).color(MUTED));
        ui.add_space(10.0);
    }

    fn files_card(
        &mut self,
        ui: &mut egui::Ui,
        caption: &str,
        filter: (&str, &[&str]),
        multiple: bool,
        slot: Slot,
    ) {
        let dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let stroke = if dragging {
            egui::Stroke::new(1.5_f32, ACCENT)
        } else {
            egui::Stroke::new(1.0_f32, CARD_STROKE)
        };
        let frame = egui::Frame::NONE
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(12))
            .stroke(stroke)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(caption).strong().size(14.0).color(ACCENT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if multiple { "Choose files…" } else { "Choose file…" };
                        if ui.button(label).on_hover_text("Or drop files here").clicked() {
                            let files = pick(filter, multiple);
                            if !files.is_empty() {
                                match slot {
                                    Slot::Main => self.form.files = files,
                                    Slot::Updates => self.form.updates = files,
                                }
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                let list = match slot {
                    Slot::Main => self.form.files.clone(),
                    Slot::Updates => self.form.updates.clone(),
                };
                if list.is_empty() {
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new("No file selected").color(MUTED).italics());
                    ui.add_space(2.0);
                } else {
                    for f in list {
                        egui::Frame::NONE
                            .fill(ROW_BG)
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(short_path(&f)).monospace());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("✕").on_hover_text("Remove").clicked()
                                            {
                                                match slot {
                                                    Slot::Main => self.form.files.retain(|x| x != &f),
                                                    Slot::Updates => self.form.updates.retain(|x| x != &f),
                                                }
                                            }
                                            if let Some(sz) = file_size(&f) {
                                                ui.label(
                                                    egui::RichText::new(sz).monospace().size(12.0).color(MUTED),
                                                );
                                            }
                                        },
                                    );
                                });
                            });
                    }
                }
            });
        self.drop_zones.push(DropZone {
            rect: frame.response.rect,
            slot,
            multiple,
            exts: filter.1.iter().map(|s| s.to_string()).collect(),
        });
        ui.add_space(8.0);
    }

    /// Record the action this form would run (for Enter) and draw the run row.
    fn arm_tool_run(&mut self, ui: &mut egui::Ui, label: &str, feature: String, ready: bool, conflicts: Vec<String>) {
        let pending = Pending::Tool {
            feature,
            inputs: self.form.files.clone(),
            opts: serde_json::json!({}),
        };
        self.run_row(ui, label, ready, pending, conflicts);
    }

    fn run_row(&mut self, ui: &mut egui::Ui, label: &str, ready: bool, pending: Pending, conflicts: Vec<String>) {
        self.armed = Some((pending, conflicts));
        ui.horizontal(|ui| {
            let b = egui::Button::new(egui::RichText::new(label).strong().color(egui::Color32::WHITE))
                .fill(ACCENT)
                .min_size(egui::vec2(180.0, 36.0));
            if ui
                .add_enabled(ready && self.worker.is_none(), b)
                .on_hover_text(label)
                .clicked()
            {
                let (p, c) = self.armed.take().expect("armed by run_row");
                self.try_run(p, c);
            }
            let hint = if !ready {
                Some("Select the required files first")
            } else if self.worker.is_some() {
                Some("Working…")
            } else {
                None
            };
            if let Some(hint) = hint {
                ui.label(egui::RichText::new(hint).size(13.0).color(MUTED));
            }
        });
    }

    fn usb_block(&mut self, ui: &mut egui::Ui, paths: &[&str]) {
        let mut changed = ui
            .checkbox(&mut self.form.usb_on, "Direct split to USB")
            .on_hover_text("Writes the split parts straight to the USB device")
            .changed();
        if self.form.usb_on {
            ui.horizontal(|ui| {
                if ui.small_button("Refresh").on_hover_text("Refresh connected USB devices").clicked()
                {
                    self.refresh_usb();
                }
                let items = self.usb_items();
                changed |= combo(ui, "usb-dev", &items, &mut self.form.usb_sel);
            });
            let items: Vec<String> = paths.iter().map(|s| s.to_string()).collect();
            changed |= combo(ui, "usb-path", &items, &mut self.form.path_sel);
        }
        if changed {
            self.remember();
        }
    }

    fn log_card(&mut self, ui: &mut egui::Ui, height: f32) {
        card_frame(ui).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Output").strong().size(14.0).color(ACCENT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.log.is_empty() {
                        if ui.small_button("Clear").on_hover_text("Clear the output").clicked() {
                            self.log.clear();
                        }
                        ui.label(
                            egui::RichText::new(format!("{} lines", self.log.len())).color(MUTED),
                        );
                    }
                });
            });
            ui.add_space(6.0);
            let inner_h = (height - 70.0).max(80.0);
            egui::ScrollArea::vertical()
                .max_height(inner_h)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.set_min_height(inner_h - 10.0);
                    if self.log.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space((inner_h * 0.3).max(16.0));
                            ui.label(
                                egui::RichText::new("Output will appear here…").color(MUTED).italics(),
                            );
                        });
                    } else {
                        for line in &self.log {
                            let rich = egui::RichText::new(line.clone()).monospace().size(13.0);
                            if line.contains("aborted")
                                || line.contains("missing")
                                || line.contains("couldn't find")
                                || line.contains("Unknown feature")
                            {
                                ui.label(rich.color(ui.visuals().warn_fg_color));
                            } else {
                                ui.label(rich);
                            }
                        }
                    }
                });
        });
    }

    // ---------- tool forms ----------

    fn split_form(&mut self, ui: &mut egui::Ui, is_xci: bool) {
        let filter = if is_xci { ("XCI", &["xci"][..]) } else { ("NSP", &["nsp"][..]) };
        self.files_card(ui, "Input files", filter, true, Slot::Main);
        let paths: &[&str] = if is_xci {
            &["SD root", "switch\\xci", "sxos\\xci"]
        } else {
            &["nsp", "switch\\nsp", "sxos\\nsp"]
        };
        let mut trim_changed = false;
        card_frame(ui).show(ui, |ui| {
            ui.label(egui::RichText::new("Split options").strong().size(14.0).color(ACCENT));
            ui.add_space(6.0);
            if is_xci {
                trim_changed = ui
                    .checkbox(&mut self.form.trim, "Trim XCI empty space")
                    .on_hover_text("Trims the empty space at the end of the XCI file")
                    .changed();
            }
            self.usb_block(ui, paths);
        });
        ui.add_space(8.0);
        if trim_changed {
            self.remember();
        }
        let dest = self.usb_dest(paths);
        let conflicts: Vec<String> = self
            .form
            .files
            .iter()
            .flat_map(|f| split_conflicts(f, dest.as_deref()))
            .collect();
        let req = SplitRequest {
            inputs: self.form.files.clone(),
            dest,
            trim: self.form.trim,
        };
        self.run_row(ui, "Split files", !self.form.files.is_empty(), Pending::Split(req), conflicts);
    }

    fn merge_form(&mut self, ui: &mut egui::Ui, is_xci: bool) {
        let caption = if is_xci { "First part (.xc0 or .00)" } else { "First part (00)" };
        let filter = if is_xci { ("Parts", &["xc0", "00"][..]) } else { ("Parts", &["00"][..]) };
        self.files_card(ui, caption, filter, false, Slot::Main);
        let kind = if is_xci { "xci" } else { "nsp" };
        let conflicts = self
            .form
            .files
            .first()
            .and_then(|f| merge_output_path(f, kind))
            .filter(|p| p.exists())
            .map(|p| vec![p.display().to_string()])
            .unwrap_or_default();
        let req = MergeRequest {
            input: self.form.files.first().cloned().unwrap_or_default(),
            kind: kind.to_string(),
        };
        self.run_row(ui, "Merge parts", !self.form.files.is_empty(), Pending::Merge(req), conflicts);
    }

    fn update_form(&mut self, ui: &mut egui::Ui, is_xci: bool) {
        let caption = if is_xci { "Base XCI" } else { "Base NSP" };
        let filter = if is_xci { ("XCI", &["xci"][..]) } else { ("NSP", &["nsp"][..]) };
        self.files_card(ui, caption, filter, false, Slot::Main);
        self.files_card(
            ui,
            "Update / DLC files",
            ("NSP/NSZ", &["nsp", "nsz"][..]),
            true,
            Slot::Updates,
        );
        let mut inputs = self.form.files.clone();
        inputs.extend(self.form.updates.clone());
        let pending = Pending::Tool {
            feature: if is_xci { "update-xci" } else { "update-nsp" }.to_string(),
            inputs,
            opts: serde_json::json!({}),
        };
        let ready = !self.form.files.is_empty() && !self.form.updates.is_empty();
        self.run_row(ui, "Update file", ready, pending, Vec::new());
    }

    fn xci_to_nsp_form(&mut self, ui: &mut egui::Ui) {
        self.files_card(ui, "Input XCI", ("XCI", &["xci"][..]), false, Slot::Main);
        card(ui, "Convert options", |ui| {
            ui.label(egui::RichText::new("Split NSP file for FAT32 — see options below.").color(MUTED));
        });
        ui.checkbox(&mut self.form.split_chk, "Split NSP file for FAT32")
            .on_hover_text("Split NSP file after converting");
        if !self.form.split_chk {
            self.form.usb_on = false;
        }
        if self.form.split_chk {
            self.usb_block(ui, &["nsp", "switch\\nsp", "sxos\\nsp"]);
        }
        ui.add_space(8.0);
        let ready = !self.form.files.is_empty();
        let opts = serde_json::json!({
            "split": self.form.split_chk,
            "dest": if self.form.usb_on { self.usb_dest(&["nsp", "switch\\nsp", "sxos\\nsp"]) } else { None::<String> },
        });
        let pending = Pending::Tool {
            feature: "xci-to-nsp".to_string(),
            inputs: self.form.files.clone(),
            opts,
        };
        self.run_row(ui, "Convert to NSP", ready, pending, Vec::new());
        if self.form.split_chk {
            self.remember();
        }
    }

    fn compress_form(&mut self, ui: &mut egui::Ui, is_xci: bool) {
        let dst = if is_xci { "XCZ" } else { "NSZ" };
        let filter = if is_xci { ("XCI", &["xci"][..]) } else { ("NSP", &["nsp"][..]) };
        self.files_card(ui, "Input files", filter, true, Slot::Main);
        let level_sel = self.form.level_sel;
        let mut new_level = level_sel;
        card(ui, "Compression level", |ui| {
            let items: Vec<String> = LEVELS.iter().map(|s| s.to_string()).collect();
            if combo(ui, "compress-level", &items, &mut new_level) {
                // persisted after the card (needs &mut self)
            }
        });
        if new_level != level_sel {
            self.form.level_sel = new_level;
            self.remember();
        }
        ui.add_space(8.0);
        let out_ext = dst.to_lowercase();
        let conflicts = self.output_conflicts(&out_ext);
        let opts = serde_json::json!({
            "level": LEVELS[self.form.level_sel.min(3)],
            "ext": out_ext,
        });
        let pending = Pending::Tool {
            feature: "compress".to_string(),
            inputs: self.form.files.clone(),
            opts,
        };
        self.run_row(ui, &format!("Compress to {}", dst), !self.form.files.is_empty(), pending, conflicts);
    }

    fn decompress_form(&mut self, ui: &mut egui::Ui, is_xcz: bool) {
        let dst = if is_xcz { "XCI" } else { "NSP" };
        let filter = if is_xcz { ("XCZ", &["xcz"][..]) } else { ("NSZ", &["nsz"][..]) };
        self.files_card(ui, "Input files", filter, true, Slot::Main);
        let out_ext = if is_xcz { "xci" } else { "nsp" };
        let conflicts = self.output_conflicts(&out_ext);
        let pending = Pending::Tool {
            feature: "decompress".to_string(),
            inputs: self.form.files.clone(),
            opts: serde_json::json!({}),
        };
        self.run_row(ui, &format!("Decompress to {}", dst), !self.form.files.is_empty(), pending, conflicts);
    }

    fn fat32_form(&mut self, ui: &mut egui::Ui) {
        let mut refresh = false;
        card_frame(ui).show(ui, |ui| {
            ui.label(egui::RichText::new("Device").strong().size(14.0).color(ACCENT));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Refresh").on_hover_text("Refresh connected USB devices").clicked() {
                    refresh = true;
                }
                let items = self.usb_items();
                combo(ui, "fmt-dev", &items, &mut self.form.fmt_sel);
            });
        });
        ui.add_space(8.0);
        if refresh {
            self.refresh_usb();
        }
        if !self.usb.is_empty() && self.worker.is_none() {
            if let Some(dev) = self.usb.get(self.form.fmt_sel) {
                let req = Fat32Request {
                    mountpoint: dev.mountpoint.clone(),
                    label: format!("{} ({:.1}GB)", dev.label, dev.free_mb as f64 / 1024.0),
                };
                let conflicts = vec![format!("ERASE ALL DATA on {}?", req.label)];
                self.run_row(ui, "Format device…", true, Pending::Fat32(req), conflicts);
            }
        }
    }

    fn nro_form(&mut self, ui: &mut egui::Ui) {
        let titleid_ok = valid_titleid(&self.form.titleid);
        card_frame(ui).show(ui, |ui| {
            ui.label(egui::RichText::new("Metadata").strong().size(14.0).color(ACCENT));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("App name");
                ui.add(egui::TextEdit::singleline(&mut self.form.appname).desired_width(240.0));
            });
            ui.horizontal(|ui| {
                ui.label("Author");
                ui.add(egui::TextEdit::singleline(&mut self.form.author).desired_width(240.0));
            });
            ui.horizontal(|ui| {
                ui.label("Version");
                ui.add(egui::TextEdit::singleline(&mut self.form.version).desired_width(240.0));
            });
            ui.horizontal(|ui| {
                ui.label("Title ID");
                ui.add(egui::TextEdit::singleline(&mut self.form.titleid).desired_width(240.0));
                if ui.small_button("Generate").clicked() {
                    self.form.titleid = generate_titleid();
                }
            });
            if !valid_titleid(&self.form.titleid) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Title ID must be 16 hex digits (0-9, A-F)",
                );
            }
        });
        ui.add_space(8.0);
        card_frame(ui).show(ui, |ui| {
            ui.label(egui::RichText::new("Icon & options").strong().size(14.0).color(ACCENT));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Icon (256\u{d7}256 JPG)");
                if ui.button("Choose\u{2026}").clicked() {
                    let files = pick(("JPG", &["jpg", "jpeg"][..]), false);
                    if !files.is_empty() {
                        self.form.icon = Some(files[0].clone());
                    }
                }
                if let Some(icon) = &self.form.icon {
                    ui.label(egui::RichText::new(short_path(icon)).monospace().color(MUTED));
                }
            });
            ui.checkbox(&mut self.form.shots, "Allow screenshots");
            ui.checkbox(&mut self.form.video, "Allow video capture");
            ui.checkbox(&mut self.form.nologo, "No startup logo")
                .on_hover_text("No startup logo, only a black screen at startup");
        });
        ui.add_space(8.0);
        card_frame(ui).show(ui, |ui| {
            ui.label(egui::RichText::new("Target").strong().size(14.0).color(ACCENT));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(self.form.core == Some(false), "Standard NRO")
                    .on_hover_text("Create a standard NRO forwarder")
                    .clicked()
                {
                    self.form.core = Some(false);
                    self.form.nro_path = "/switch/App-Dir/App.nro".into();
                }
                if ui
                    .selectable_label(self.form.core == Some(true), "RetroArch core")
                    .on_hover_text("Create a RetroArch core forwarder")
                    .clicked()
                {
                    self.form.core = Some(true);
                    self.form.nro_path = "/retroarch/cores/core.nro".into();
                }
            });
            ui.horizontal(|ui| {
                ui.label(if self.form.core == Some(true) { "Core path" } else { "NRO path" });
                ui.add(egui::TextEdit::singleline(&mut self.form.nro_path).desired_width(380.0));
            });
            if self.form.core == Some(true) {
                ui.horizontal(|ui| {
                    ui.label("Roms path");
                    ui.add(egui::TextEdit::singleline(&mut self.form.rom_path).desired_width(380.0));
                });
            }
        });
        ui.add_space(8.0);
        let ready = self.form.core.is_some() && titleid_ok;
        let opts = serde_json::json!({
            "appname": self.form.appname,
            "titleid": self.form.titleid,
            "author": self.form.author,
            "version": self.form.version,
            "nologo": self.form.nologo,
            "screenshots": self.form.shots,
            "videocapture": self.form.video,
            "mode": if self.form.core == Some(true) { "core" } else { "nro" },
            "path": self.form.nro_path,
            "rompath": self.form.rom_path,
        });
        let pending = Pending::Tool {
            feature: "nro-forwarder".to_string(),
            inputs: vec![self.form.icon.clone().unwrap_or_default()],
            opts,
        };
        self.run_row(ui, "Create forwarder", ready, pending, Vec::new());
    }
}

fn card_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::NONE
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .stroke(egui::Stroke::new(1.0_f32, CARD_STROKE))
}

fn card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    card_frame(ui).show(ui, |ui| {
        ui.label(egui::RichText::new(title).strong().size(14.0).color(ACCENT));
        ui.add_space(6.0);
        body(ui);
    });
    ui.add_space(8.0);
}

// ---------- shared widgets ----------

/// Returns whether the selection changed (callers persist it).
fn combo(ui: &mut egui::Ui, id: &str, items: &[String], sel: &mut usize) -> bool {
    egui::ComboBox::from_id_salt(id)
        .selected_text(items.get(*sel).cloned().unwrap_or_default())
        .width(140.0)
        .show_ui(ui, |ui| {
            for (i, it) in items.iter().enumerate() {
                if ui.selectable_value(sel, i, it).changed() {
                    return true;
                }
            }
            false
        })
        .inner
        .unwrap_or(false)
}

fn pick(filter: (&str, &[&str]), multiple: bool) -> Vec<String> {
    let fd = rfd::FileDialog::new().add_filter(filter.0, filter.1);
    let res = if multiple {
        fd.pick_files()
    } else {
        fd.pick_file().map(|p| vec![p])
    };
    res.map(|v| v.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

fn short_path(p: &str) -> String {
    let name = std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned());
    name.unwrap_or_else(|| p.to_string())
}

/// hacbrewpack needs a 16-char hex Title ID; check inline instead of failing at run time.
fn valid_titleid(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn file_size(path: &str) -> Option<String> {
    let bytes = std::fs::metadata(path).ok()?.len();
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GB {
        Some(format!("{:.2} GB", bytes as f64 / GB))
    } else {
        Some(format!("{:.1} MB", bytes as f64 / MB))
    }
}

fn fmt_elapsed(d: Duration) -> String {
    let millis = d.as_millis();
    if millis < 1_000 {
        format!("{} ms", millis)
    } else {
        let secs = (millis / 1_000) as u64;
        if secs >= 60 {
            format!("{} minutes {} seconds", secs / 60, secs % 60)
        } else {
            // Keep one decimal for short runs so sub-second-cost ops don't read "0 seconds".
            if millis < 10_000 {
                format!("{:.1} seconds", millis as f64 / 1_000.0)
            } else {
                format!("{} seconds", secs)
            }
        }
    }
}
