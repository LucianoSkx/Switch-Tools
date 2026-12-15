#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(unused_imports)]
use std::fs::{self, File};
#[allow(unused_imports)]
use std::path::{Path, PathBuf};
#[allow(unused_imports)]
use std::process::{Child, Command, Stdio};
#[allow(unused_imports)]
use std::sync::atomic::{AtomicBool, Ordering};
#[allow(unused_imports)]
use std::sync::{mpsc, Mutex};

pub mod bridge;
pub mod core;
pub mod nro;
pub mod ops;
pub mod runner;
pub mod tools;

pub(crate) use core::*;
pub(crate) use nro::*;
pub(crate) use ops::*;
pub(crate) use runner::*;
pub(crate) use tools::*;

pub use core::{
    app_log, app_log_reset, changelog_text, generate_titleid, info_text, keys_status, load_config,
    open_url, save_config, usb_devices, Config, KeysStatus, ProgressTx, UsbDevice,
};
pub use ops::{
    fat32_format, merge_files, merge_output_path, split_conflicts, split_files, Fat32Request,
    MergeRequest, OpResult, SplitRequest,
};
pub use runner::op_cancel;
pub use tools::{tool_run, ToolRequest, ToolRun};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Tests touching the shared app/bin dirs (fakes + outputs next to the
    // test binary) must not run concurrently: parallel runners interleave
    // setup/cleanup and flake (e.g. NRO missing its fake helpers' outputs).
    static DIRS_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn part_naming_xci() {
        let name = "Game.xci";
        let stem = name.to_lowercase().replace(".xci", "_splitted.xc");
        assert_eq!(stem, "game_splitted.xc");
        assert_eq!(format!("{}{}", stem, 0), "game_splitted.xc0");
        assert_eq!(format!("{}{}", stem, 1), "game_splitted.xc1");
    }

    #[test]
    fn part_naming_nsp() {
        let name = "Game.nsp";
        let folder = name.to_lowercase().replace(".nsp", "_splitted.nsp");
        assert_eq!(folder, "game_splitted.nsp");
        assert_eq!(format!("{:02}", 0), "00");
        assert_eq!(format!("{:02}", 12), "12");
    }

    #[test]
    fn merge_output_naming() {
        // XCI .xc0 scheme: merged XCI beside the parts (SE fixup resolves the double append).
        let p = merge_output_path("/data/Game.xc0", "xci").unwrap();
        assert_eq!(p, PathBuf::from("/data/Game_merged.xci"));
        let p = merge_output_path("/data/Game.xci.00", "xci").unwrap();
        assert_eq!(p, PathBuf::from("/data/Game_merged.xci"));
        // NSP "00" scheme: named after the parts folder, written one level up.
        let p = merge_output_path("/sd/Game_splitted.nsp/00", "nsp").unwrap();
        assert_eq!(p, PathBuf::from("/sd/Game_merged.nsp"));
    }

    #[test]
    fn split_conflicts_detects_existing_parts() {
        let dir = std::env::temp_dir().join(format!("st-conflict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.display().to_string();
        std::fs::write(dir.join("Game_splitted.xc0"), b"x").unwrap();
        std::fs::write(dir.join("Game_splitted.xc1"), b"x").unwrap();
        let got = split_conflicts(&format!("{}/Game.xci", d), Some(&d));
        assert_eq!(
            got,
            vec![
                format!("{}/Game_splitted.xc0", d),
                format!("{}/Game_splitted.xc1", d)
            ]
        );
        std::fs::create_dir_all(dir.join("Game_splitted.nsp")).unwrap();
        let got = split_conflicts(&format!("{}/Game.nsp", d), Some(&d));
        assert_eq!(got, vec![format!("{}/Game_splitted.nsp", d)]);
        let got = split_conflicts("/tmp/st-conflict-none.xci", Some(&d));
        assert!(got.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trim_detects_ff_runs() {
        let empty = vec![0xFFu8; 4096];
        let data = vec![0x41u8; 4096];
        let mixed = {
            let mut v = vec![0x41u8; 100];
            v.extend(std::iter::repeat(0xFFu8).take(12));
            v.extend(std::iter::repeat(0x42u8).take(100));
            v
        };
        assert!(chunk_is_empty_ff(&empty));
        assert!(!chunk_is_empty_ff(&data));
        assert!(chunk_is_empty_ff(&mixed));
    }

    #[test]
    fn titleid_format() {
        let id = generate_titleid();
        assert_eq!(id.len(), 16);
        assert!(id.starts_with("01"));
        assert!(id.ends_with("000"));
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    fn tool_req(feature: &str, inputs: &[&str]) -> ToolRequest {
        ToolRequest {
            feature: feature.to_string(),
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            opts: serde_json::json!({}),
        }
    }

    #[test]
    fn plan_xci_to_nsp_argv() {
        let r = tool_req("xci-to-nsp", &["/tmp/Game.xci"]);
        let p = build_plan(&r, "/tmp/Game.xci").unwrap();
        assert_eq!(p.tool, "4nxci");
        assert_eq!(p.argv[0], "-r");
        assert_eq!(p.argv[1], "-k");
        assert!(p.argv[2].ends_with("prod.keys") || p.argv[2].ends_with("keys.dat"));
        assert_eq!(p.argv[3], "/tmp/Game.xci");
        assert!(p.list.is_none());
    }

    #[test]
    fn plan_update_batches_all_inputs_into_list() {
        let r = tool_req("update-xci", &["/tmp/base.xci", "/tmp/upd.nsp"]);
        let p = build_plan(&r, "/tmp/base.xci").unwrap();
        assert_eq!(p.tool, "squirrel");
        assert_eq!(
            p.list.unwrap(),
            vec!["/tmp/base.xci".to_string(), "/tmp/upd.nsp".to_string()]
        );
        let joined = p.argv.join(" ");
        assert!(joined.contains("-t xci"));
        assert!(joined.contains("-tfile"));
    }

    #[test]
    fn summary_lines_start_at_summary() {
        let out = "stuff\nnoise\nSummary:\n  Foo: 1\n\n  Bar: 2\n";
        assert_eq!(summary_lines(out), vec!["Summary:", "Foo: 1", "Bar: 2"]);
    }

    #[test]
    fn fw_version_matches_content_id() {
        let csv = "13.1.0;AAA111\n14.2.0;BBB222\n";
        assert_eq!(fw_version(&["system_1420.nca".to_string()], csv), "");
        assert_eq!(fw_version(&["0100BBB222999000.nca".to_string()], csv), "14.2.0");
    }

    #[test]
    fn parse_save_header_fields() {
        let out = "Title ID: 0100ABCD12340000\nUser ID: 0000000000000001\nSave ID: F00DBEEF\nSave Type: 1\nTimestamp: 2021-05-04 13:37:00\n";
        let (is_save, title, user, save_id, ts) = parse_save_header(out);
        assert!(is_save);
        assert_eq!(title, "0100ABCD12340000");
        assert_eq!(user, "0000000000000001");
        assert_eq!(save_id, "F00DBEEF");
        assert_eq!(ts, "2021-05-04 13-37-00");
    }

    #[test]
    fn parse_save_header_rejects_non_save() {
        let (is_save, ..) = parse_save_header("error: something went wrong\n");
        assert!(!is_save);
    }

    #[test]
    fn tool_run_reports_missing_tool_with_command() {
        // renxpack: no other test creates it, so the "missing" branch is stable.
        let r = tool_req("patch-nsp", &["/tmp/Base.nsp"]);
        let (tx, _rx) = std::sync::mpsc::channel();
        let res = tool_run(&tx, r);
        assert!(res.missing);
        assert!(res.command.starts_with("renxpack "));
        assert!(res.command.ends_with("/tmp/Base.nsp"));
    }

    #[cfg(unix)]
    #[test]
    fn tool_run_executes_helper_and_finds_output() {
        let _guard = DIRS_LOCK.lock().unwrap();
        use std::os::unix::fs::PermissionsExt;
        let exe = bin_dir().join("squirrel");
        fs::create_dir_all(bin_dir()).unwrap();
        // Fake squirrel: parses -o, writes <out>/Game.nsp.
        fs::write(
            &exe,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-o\" ]; then out=$2; fi; shift; done\nmkdir -p \"$out\" && echo fake > \"$out/Game.nsp\"\n",
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();

        let r = tool_req("update-nsp", &["/tmp/base.nsp"]);
        let (tx, _rx) = std::sync::mpsc::channel();
        let res = tool_run(&tx, r);
        let text = res.messages.join("");

        let _ = fs::remove_file(&exe);
        let _ = fs::remove_file(app_dir().join("Game.nsp"));

        assert!(!res.missing, "fake squirrel exists: {:?}", res);
        assert!(text.contains("Updating finished /tmp/base.nsp"), "{}", text);
        assert!(text.contains("updated file: Game.nsp"), "{}", text);
    }

    #[cfg(unix)]
    #[test]
    fn decompress_publishes_next_to_its_input() {
        let _guard = DIRS_LOCK.lock().unwrap();
        use std::os::unix::fs::PermissionsExt;
        let dir = std::path::PathBuf::from("/tmp/opencode-decompress-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("Game.nsz");
        fs::write(&input, b"fixture").unwrap();

        let exe = bin_dir().join("squirrel");
        fs::create_dir_all(bin_dir()).unwrap();
        fs::write(
            &exe,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-o\" ]; then out=$2; fi; shift; done\nmkdir -p \"$out\" && echo fake > \"$out/Game.nsp\"\n",
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();

        let r = tool_req("decompress", &[input.to_str().unwrap()]);
        let (tx, _rx) = std::sync::mpsc::channel();
        let res = tool_run(&tx, r);

        let _ = fs::remove_file(&exe);
        let published = dir.join("Game.nsp").is_file();
        let stray = app_dir().join("Game.nsp").is_file();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(app_dir().join("Game.nsp"));

        assert!(!res.missing, "fake squirrel exists: {:?}", res);
        assert!(published, "decompressed file belongs next to its input: {:?}", res.messages);
        assert!(!stray, "it must not land in the portable folder");
    }

    #[test]
    fn control_xml_matches_sak_template() {
        let xml = control_xml("2.5", true, false);
        assert_eq!(xml.matches("<Title>").count(), 12);
        assert_eq!(xml.matches("<SupportedLanguage>").count(), 11);
        assert!(xml.contains("<Name>hbl</Name>"));
        assert!(xml.contains("<DisplayVersion>2.5</DisplayVersion>"));
        assert!(xml.contains("<Screenshot>Allow</Screenshot>"));
        assert!(xml.contains("<VideoCapture>Disable</VideoCapture>"));
        assert!(xml.contains("<Organization>CERO</Organization>"));
        assert!(xml.trim_end().ends_with("</Application>"));
    }

    #[test]
    fn nro_forwarder_rejects_bad_titleid() {
        let r = tool_req("nro-forwarder", &["/tmp/icon.jpg"]);
        let (tx, _rx) = std::sync::mpsc::channel();
        let msg = nro_forwarder(&r, Path::new("/nonexistent/hacbrewpack"), &tx);
        assert_eq!(msg, "failed, TitleID must be 16 chars!\n");
    }

    #[cfg(unix)]
    #[test]
    fn nro_forwarder_end_to_end_with_fake_helpers() {
        let _guard = DIRS_LOCK.lock().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(bin_dir()).unwrap();

        // Fake hptnacp: --output <file> → writes the nacp.
        let hptnacp = bin_dir().join("hptnacp");
        fs::write(
            &hptnacp,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"--output\" ]; then out=$2; fi; shift; done\nmkdir -p \"$(dirname \"$out\")\" && echo nacp > \"$out\"\n",
        )
        .unwrap();
        fs::set_permissions(&hptnacp, fs::Permissions::from_mode(0o755)).unwrap();
        // Fake hacbrewpack: --nspdir <dir> → writes one nsp.
        let hacbrewpack = bin_dir().join("hacbrewpack");
        fs::write(
            &hacbrewpack,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"--nspdir\" ]; then d=$2; fi; shift; done\nmkdir -p \"$d\" && echo nsp > \"$d/05D37A1090380000.nsp\"\n",
        )
        .unwrap();
        fs::set_permissions(&hacbrewpack, fs::Permissions::from_mode(0o755)).unwrap();
        for asset in ["nro_fw_main", "nro_fw_main.npdm", "nro_fw_NintendoLogo.png", "nro_fw_StartupMovie.gif"] {
            fs::write(bin_dir().join(asset), b"x").unwrap();
        }
        let icon = std::env::temp_dir().join("sak_nro_test_icon.jpg");
        fs::write(&icon, b"jpg").unwrap();

        let r = ToolRequest {
            feature: "nro-forwarder".to_string(),
            inputs: vec![icon.to_string_lossy().into_owned()],
            opts: serde_json::json!({
                "appname": "MyApp", "titleid": "05D37A1090380000", "author": "me",
                "version": "2.5", "screenshots": true, "videocapture": false,
                "mode": "nro", "path": "/switch/App/App.nro", "rompath": ""
            }),
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let res = tool_run(&tx, r);
        let text = res.messages.join("");
        let dest = app_dir().join("MyApp-05D37A1090380000.nsp");

        // Switch Tools removes the work dir when the feature ends.
        let workdir_gone = !app_dir().join("nroforwarder").exists();
        for p in [
            hptnacp, hacbrewpack, dest, icon,
            bin_dir().join("nro_fw_main"),
            bin_dir().join("nro_fw_main.npdm"),
            bin_dir().join("nro_fw_NintendoLogo.png"),
            bin_dir().join("nro_fw_StartupMovie.gif"),
        ] {
            let _ = fs::remove_file(p);
        }

        assert!(!res.missing, "{:?}", res);
        assert!(text.starts_with("NRO forwarder created: "), "{}", text);
        assert!(text.contains("MyApp-05D37A1090380000.nsp"), "{}", text);
        assert!(workdir_gone);
    }

    #[cfg(unix)]
    #[test]
    fn convert_with_split_option_splits_the_nsp() {
        let _guard = DIRS_LOCK.lock().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(bin_dir()).unwrap();
        // Fake 4nxci: writes <stem>.nsp next to the input and prints a Summary,
        // like the real tool.
        let exe = bin_dir().join("4nxci");
        fs::write(
            &exe,
            "#!/bin/sh\nfor a in \"$@\"; do if [ -f \"$a\" ]; then in=\"$a\"; fi; done\nbase=${in%.xci}\necho nsp > \"$base.nsp\"\necho \"Summary:\"\necho \"  TitleID: 0100ABCD12340000\"\necho \"  Filename: sak_conv_split_test.nsp\"\n",
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let xci = std::env::temp_dir().join("sak_conv_split_test.xci");
        fs::write(&xci, b"x").unwrap();

        let r = ToolRequest {
            feature: "xci-to-nsp".to_string(),
            inputs: vec![xci.to_string_lossy().into_owned()],
            opts: serde_json::json!({ "split": true }),
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let res = tool_run(&tx, r);
        let text = res.messages.join("");

        let _ = fs::remove_file(&exe);
        let _ = fs::remove_file(&xci);
        let _ = fs::remove_file(std::env::temp_dir().join("sak_conv_split_test.nsp"));

        assert!(text.starts_with("Converting finished "), "{}", text);
        // The fake nsp is tiny, so the split stops at Switch Tools' 4GB gate — which
        // proves the post-convert split actually ran.
        assert!(text.contains("Splitting for sak_conv_split_test.nsp aborted"), "{}", text);
        assert!(text.contains("FileSize is lower than 4GB"), "{}", text);
    }

    #[test]
    fn device_for_mountpoint_reads_proc_mounts() {
        assert!(device_for_mountpoint("/").is_some());
        assert!(device_for_mountpoint("/definitely/not/mounted-xyz").is_none());
    }

    #[test]
    fn converted_nsp_parses_summary_and_resolves_paths() {
        let dir = std::env::temp_dir().join("sak_conv_resolve_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let xci = dir.join("sample_conv.xci");
        let nsp = dir.join("sample_conv.nsp");
        fs::write(&xci, b"x").unwrap();
        fs::write(&nsp, b"y").unwrap();
        let xi = xci.to_string_lossy().into_owned();

        // Relative token → resolved next to the input (4nxci's output dir).
        let out = "4nxci\nSummary:\n  Filename: sample_conv.nsp\n";
        assert_eq!(converted_nsp(out, &xi), Some(nsp.clone()));

        // Windows drive token (fields [2]/[3]) → <stem>.nsp fallback.
        let out = "Summary:\n  Filename: D:\\dir\\sample_conv.nsp\n";
        assert_eq!(converted_nsp(out, &xi), Some(nsp.clone()));

        // No .nsp named in the Summary → Switch Tools never splits.
        assert_eq!(converted_nsp("Summary:\n  TitleID: 0100\n", &xi), None);
        // Summary naming an .nsp that exists nowhere → silent, no split.
        assert_eq!(converted_nsp("Summary:\n  Filename: ghost.nsp\n", &xi), None);

        fs::remove_dir_all(&dir).unwrap();
    }
}
