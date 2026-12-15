use crate::core::*;
use crate::ops::*;
use crate::runner::*;
use crate::tools::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

/// Switch Tools' static control.xml template (script.au3:18363); only the screenshot
/// flag, video-capture flag and display version vary.
pub(crate) fn control_xml(version: &str, screenshots: bool, video: bool) -> String {
    const LANGS: [&str; 12] = [
        "AmericanEnglish", "BritishEnglish", "Japanese", "French", "German",
        "LatinAmericanSpanish", "Spanish", "Italian", "Dutch", "CanadianFrench",
        "Portuguese", "Russian",
    ];
    const SUPPORTED: [&str; 11] = [
        "AmericanEnglish", "BritishEnglish", "Japanese", "French", "German",
        "LatinAmericanSpanish", "Spanish", "Italian", "Dutch", "CanadianFrench", "Russian",
    ];
    const RATINGS: [(&str, &str); 9] = [
        ("CERO", "12"), ("ESRB", "10"), ("USK", "12"), ("PEGI", "12"),
        ("PEGIPortugal", "12"), ("PEGIBBFC", "12"), ("Russian", "12"), ("ACB", "13"), ("OFLC", "13"),
    ];

    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Application>\n",
    );
    for lang in LANGS {
        x += "<Title>\n";
        x += &format!("<Language>{}</Language>\n", lang);
        x += "<Name>hbl</Name>\n<Publisher>Unspecified Author</Publisher>\n</Title>\n";
    }
    x += "<Isbn/>\n<StartupUserAccount>None</StartupUserAccount>\n";
    x += "<UserAccountSwitchLock>Disable</UserAccountSwitchLock>\n<ParentalControl>None</ParentalControl>\n";
    for lang in SUPPORTED {
        x += &format!("<SupportedLanguage>{}</SupportedLanguage>\n", lang);
    }
    x += &format!("<Screenshot>{}</Screenshot>\n", if screenshots { "Allow" } else { "Deny" });
    x += &format!("<VideoCapture>{}</VideoCapture>\n", if video { "Enable" } else { "Disable" });
    x += "<PresenceGroupId>0x0104444444441001</PresenceGroupId>\n";
    x += &format!("<DisplayVersion>{}</DisplayVersion>\n", version);
    for (org, age) in RATINGS {
        x += &format!("<Rating>\n<Organization>{}</Organization>\n<Age>{}</Age>\n</Rating>\n", org, age);
    }
    x += concat!(
        "<DataLossConfirmation>Required</DataLossConfirmation>\n",
        "<PlayLogPolicy>All</PlayLogPolicy>\n",
        "<SaveDataOwnerId>0x0104444444441001</SaveDataOwnerId>\n",
        "<UserAccountSaveDataSize>0x0000000000000000</UserAccountSaveDataSize>\n",
        "<UserAccountSaveDataJournalSize>0x0000000000000000</UserAccountSaveDataJournalSize>\n",
        "<DeviceSaveDataSize>0x0000000000000000</DeviceSaveDataSize>\n",
        "<DeviceSaveDataJournalSize>0x0000000000000000</DeviceSaveDataJournalSize>\n",
        "<BcatDeliveryCacheStorageSize>0x0000000000000000</BcatDeliveryCacheStorageSize>\n",
        "<ApplicationErrorCodeCategory/>\n",
        "<AddOnContentBaseId>0x0104444444442001</AddOnContentBaseId>\n",
        "<LogoType>Nintendo</LogoType>\n",
        "<LocalCommunicationId>0x0104444444441001</LocalCommunicationId>\n",
        "<LogoHandling>Auto</LogoHandling>\n",
        "<SeedForPseudoDeviceId>0x0000000000000000</SeedForPseudoDeviceId>\n",
        "<BcatPassphrase/>\n",
        "<AddOnContentRegistrationType>AllOnLaunch</AddOnContentRegistrationType>\n",
        "<UserAccountSaveDataSizeMax>0x0000000000000000</UserAccountSaveDataSizeMax>\n",
        "<UserAccountSaveDataJournalSizeMax>0x0000000000000000</UserAccountSaveDataJournalSizeMax>\n",
        "<DeviceSaveDataSizeMax>0x0000000000000000</DeviceSaveDataSizeMax>\n",
        "<DeviceSaveDataJournalSizeMax>0x0000000000000000</DeviceSaveDataJournalSizeMax>\n",
        "<TemporaryStorageSize>0x0000000000000000</TemporaryStorageSize>\n",
        "<CacheStorageSize>0x0000000000000000</CacheStorageSize>\n",
        "<CacheStorageJournalSize>0x0000000000000000</CacheStorageJournalSize>\n",
        "<CacheStorageDataAndJournalSizeMax>0x0000000000000000</CacheStorageDataAndJournalSizeMax>\n",
        "<CacheStorageIndexMax>0x0000000000000000</CacheStorageIndexMax>\n",
        "<Hdcp>None</Hdcp>\n",
        "<CrashReport>Deny</CrashReport>\n",
        "<RuntimeAddOnContentInstall>Deny</RuntimeAddOnContentInstall>\n",
        "<PlayLogQueryableApplicationId>0x0000000000000000</PlayLogQueryableApplicationId>\n",
        "<PlayLogQueryCapability>None</PlayLogQueryCapability>\n",
        "<Repair>None</Repair>\n",
        "<Attribute>None</Attribute>\n",
        "<ProgramIndex>0</ProgramIndex>\n",
        "<RequiredNetworkServiceLicenseOnLaunch>None</RequiredNetworkServiceLicenseOnLaunch>\n",
        "</Application>\n",
    );
    x
}

pub(crate) const NRO_MISSING: &str =
    "failed, missing files!\nPlease check for updates or redownload latest SAK\n";

/// Switch Tools' _NROFORWARDER (script.au3:18318): hptnacp builds control.nacp from
/// control.xml, the icon/bin assets fill control/exefs/logo, romfs gets the
/// argv files, then hacbrewpack packs the NSP.
/// Switch Tools removes the work dir whenever the feature ends (script.au3:18642).
pub(crate) fn nro_forwarder(req: &ToolRequest, hacbrewpack: &Path, tx: &ProgressTx) -> String {
    let msg = nro_forwarder_inner(req, hacbrewpack, tx);
    let _ = fs::remove_dir_all(app_dir().join("nroforwarder"));
    msg
}

pub(crate) fn nro_forwarder_inner(req: &ToolRequest, hacbrewpack: &Path, _tx: &ProgressTx) -> String {
    let o = &req.opts;
    let s = |k: &str, d: &str| -> String { o.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string() };
    let titleid = s("titleid", "");
    if titleid.len() != 16 {
        return "failed, TitleID must be 16 chars!\n".to_string();
    }
    let appname = s("appname", "TITLE NAME");
    let version = s("version", "1.0");
    let nro_path = s("path", "/switch/App-Dir/App.nro");
    let rom_path = s("rompath", "");
    let core = o.get("mode").and_then(|v| v.as_str()) == Some("core");
    let screenshots = o.get("screenshots").and_then(|v| v.as_bool()).unwrap_or(false);
    let video = o.get("videocapture").and_then(|v| v.as_bool()).unwrap_or(false);
    let icon = req.inputs.first().map(String::as_str).unwrap_or("");

    let nro = app_dir().join("nroforwarder");
    let _ = fs::remove_dir_all(&nro);
    for sub in ["control", "exefs", "logo", "romfs"] {
        if fs::create_dir_all(nro.join(sub)).is_err() {
            return NRO_MISSING.to_string();
        }
    }

    let xml_path = nro.join("control.xml");
    let nacp_path = nro.join("control/control.nacp");
    if fs::write(&xml_path, control_xml(&version, screenshots, video)).is_err() {
        return NRO_MISSING.to_string();
    }

    let hptnacp = find_tool("hptnacp").expect("checked in tool_run");
    let plan = Planned {
        tool: "hptnacp".to_string(),
        argv: vec![
            "--action".to_string(),
            "createnacp".to_string(),
            "--input".to_string(),
            ps(&xml_path),
            "--output".to_string(),
            ps(&nacp_path),
        ],
        cwd: app_dir(),
        list: None,
    };
    match run_external(&hptnacp, &plan, _tx) {
        Ok(out) if out.cancelled => return "canceled\n".to_string(),
        Ok(_) => {}
        Err(e) => return format!("failed\n{}\n", e),
    }
    let mut missing: Vec<&str> = Vec::new();
    if !nacp_path.is_file() {
        missing.push("hptnacp output (control/control.nacp)");
    } else {
        let _ = fs::remove_file(&xml_path);
    }

    // Switch Tools copies the JPG as-is; no conversion.
    if !icon.is_empty() && Path::new(icon).is_file() {
        let _ = fs::copy(icon, nro.join("control/icon_AmericanEnglish.dat"));
    } else {
        missing.push("icon JPG");
    }
    for (src_name, dst) in [("nro_fw_main", "exefs/main"), ("nro_fw_main.npdm", "exefs/main.npdm")] {
        let src = bin_dir().join(src_name);
        if src.is_file() {
            let _ = fs::copy(&src, nro.join(dst));
        } else {
            missing.push(src_name);
        }
    }
    // custom/ overrides the packaged logo files.
    for (custom_name, bin_name, dst) in [
        ("NintendoLogo.png", "nro_fw_NintendoLogo.png", "logo/NintendoLogo.png"),
        ("StartupMovie.gif", "nro_fw_StartupMovie.gif", "logo/StartupMovie.gif"),
    ] {
        let custom = app_dir().join("custom").join(custom_name);
        let fallback = bin_dir().join(bin_name);
        if custom.is_file() {
            let _ = fs::copy(&custom, nro.join(dst));
        } else if fallback.is_file() {
            let _ = fs::copy(&fallback, nro.join(dst));
        } else {
            missing.push(bin_name);
        }
    }
    if !missing.is_empty() {
        return format!("{}missing: {}\n", NRO_MISSING, missing.join(", "));
    }

    let next_argv = if core {
        format!("sdmc:{} \"sdmc:{}\"", nro_path, rom_path)
    } else {
        format!("sdmc:{}", nro_path)
    };
    if fs::write(nro.join("romfs/nextArgv"), next_argv).is_err()
        || fs::write(nro.join("romfs/nextNroPath"), format!("sdmc:{}", nro_path)).is_err()
    {
        return NRO_MISSING.to_string();
    }

    let plan = match build_plan(req, "") {
        Ok(p) => p,
        Err(e) => return e,
    };
    match run_external(hacbrewpack, &plan, _tx) {
        Ok(out) if out.cancelled => "canceled\n".to_string(),
        Err(e) => format!("failed\n{}\n", e),
        Ok(_) => match find_newest_of_ext(&nro.join("hcb_nsp"), "nsp") {
            Some(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dest = app_dir().join(format!("{}-{}", appname, name));
                let _ = fs::copy(&path, &dest);
                format!("created: {}\n", ps(&dest))
            }
            None => format!("create failed: {}\n", appname),
        },
    }
}
