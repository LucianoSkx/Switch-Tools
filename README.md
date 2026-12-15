<div align="center">

<img src="src-tauri/icons/icon.png" width="96" alt="Switch Tools icon">

# Switch Tools — Linux

**SAK (Switch Army Knife) rebuilt for Linux — Flutter frontend, Rust backend.**

Unofficial Linux port of [SAK v0.7.14](https://github.com/dezem/SAK) by dezem
(upstream archived, read-only since 2023). Same workflow as the original —
app, helpers and data in one portable folder — with a modern Material 3
interface in Flutter talking to a small Rust backend that shells out to the
same helpers SAK used.

[![Build AppImage](https://github.com/LucianoSkx/Switch-Tools/actions/workflows/build-appimage.yml/badge.svg)](https://github.com/LucianoSkx/Switch-Tools/actions/workflows/build-appimage.yml)
[![Latest release](https://img.shields.io/github/v/release/LucianoSkx/Switch-Tools)](https://github.com/LucianoSkx/Switch-Tools/releases)
![Flutter](https://img.shields.io/badge/Flutter-3.50-02569B?logo=flutter&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-backend-DEA584?logo=rust&logoColor=white)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

<p align="center">
  <img src="docs/screenshot.png" width="900" alt="Switch Tools main window">
</p>

## Features

Same 18 tools as SAK v0.7.14, grouped the same way in the sidebar:

| Group | Tool | What it does |
|-------|------|--------------|
| XCI | XCI to NSP | Convert XCI to NSP (4NXCI), optional FAT32 split after convert |
| XCI | XCI to XCZ | Compress XCI to XCZ (zstd, levels FAST / INTERMEDIATE / AVERAGE / HARD) |
| XCI | XCZ to XCI | Decompress XCZ back to XCI |
| XCI | XCI split | Split XCI into < 4 GiB parts for FAT32 (optional 0xFF trim) |
| XCI | XCI merge | Merge `.xc0` / `.xci.00` parts back into one XCI |
| XCI | Update XCI | Apply update and/or DLC NSP/NSZ onto a base XCI |
| XCI | Patch XCI | Patch XCI to run on lower firmware |
| XCI | Extract FW | Extract firmware from XCI, renamed to `Firmware X.X.X` via `fw_nca_mapping.csv` |
| NSP | NSP to XCI | Convert NSP to XCI |
| NSP | NSP to NSZ | Compress NSP to NSZ (zstd, same 4 levels) |
| NSP | NSZ to NSP | Decompress NSZ back to NSP |
| NSP | NSP split | Split NSP into < 4 GiB parts (folder with `00`, `01`, …) |
| NSP | NSP merge | Merge split NSP folder back into one NSP |
| NSP | Update NSP | Apply update and/or DLC NSP/NSZ onto a base NSP |
| NSP | Patch NSP | Patch NSP to run on lower firmware (reNXpack) |
| MISC | NRO forwarder | Build a forwarder NSP for homebrew NRO or RetroArch core (custom Title ID, icon, version) |
| MISC | Extract Save | Extract saves from an eMMC / User partition dump |
| MISC | Fat32 Format | Format a USB device to FAT32 (any size, uses `mkfs.vfat`; **erases everything**) |

Every operation shows live progress, a Cancel button, and an activity log
(mirrored to `SwitchTools.log` next to the AppImage). Files can also be
dropped straight onto the file cards, and choices like the USB destination,
XCI trim and compression level are remembered in `switchtools.json`.

## Quick start

**Option A — download the release (no compile):**

1. Grab `SwitchTools-linux-x86_64.tar.gz` from the
   [Releases](https://github.com/LucianoSkx/Switch-Tools/releases).
2. Extract it — you get a `SWITCH_TOOLS/` folder.
3. Drop your keys in (see [Keys](#keys)), run the AppImage:

```sh
tar -xzf SwitchTools-linux-x86_64.tar.gz
cp ~/prod.keys SWITCH_TOOLS/bin/   # or keys.dat
./SWITCH_TOOLS/SwitchTools.AppImage
```

**Option B — build from source (one command):**

```sh
git clone https://github.com/LucianoSkx/Switch-Tools.git switch-tools
cd switch-tools
./setup.sh
```

When it finishes, `SWITCH_TOOLS/` inside the repo holds the AppImage + `bin/` +
`NSC_BUILDER/` — self-contained, movable anywhere (including a USB stick).
Intermediate build dirs (`.build/`, `src-tauri/target/`, `app/build/`) are
removed automatically; just run `./setup.sh` again to rebuild.

## Requirements

Build-time tools checked by `setup.sh`: `git make gcc g++ python3 curl 7z cargo`,
the **Flutter SDK** (`flutter` on PATH), plus `mksquashfs` (AppImage packing).
Runtime for FAT32 format: `pkexec` (polkit) + `mkfs.vfat` (dosfstools).

Arch:

```sh
sudo pacman -S --needed git make gcc python p7zip curl rust squashfs-tools dosfstools polkit
# Flutter SDK: install from https://docs.flutter.dev/get-started/install/linux
```

Debian / Ubuntu (same set as CI, plus the Flutter SDK above):

```sh
sudo apt-get install -y build-essential pkg-config curl git make python3 python3-venv \
  p7zip-full squashfs-tools dosfstools policykit-1 \
  clang cmake ninja-build libgtk-3-dev libstdc++-12-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Other distros: install the equivalents of the packages above.

## Usage

### Keys

The only file you must provide yourself. Copy **one** of them into `bin/`:

```sh
cp ~/prod.keys SWITCH_TOOLS/bin/   # or keys.dat
```

> **34-digit key quirk:** some key packs ship `master_kek` / mariko keys with a
> trailing `00` (34 hex digits). hactool rejects the whole file with
> `must be 32 hex digits`. Open the file and delete the trailing `00` on those
> lines — leave everything else untouched.

### Running

```sh
./SWITCH_TOOLS/SwitchTools.AppImage
```

Dev run without packaging (build the backend once so the app finds it next to
the `bin/` helpers):

```sh
cargo build --release --manifest-path src-tauri/Cargo.toml
mkdir -p SWITCH_TOOLS && cp src-tauri/target/release/sak-linux SWITCH_TOOLS/sak-backend
cd app && SAK_BACKEND="$PWD/../SWITCH_TOOLS/sak-backend" flutter run -d linux
```

Step-by-step manual build (what `setup.sh` does):

```sh
scripts/build-tools.sh                              # compiles helpers into bin/, prepares NSC_BUILDER/
cargo build --release --manifest-path src-tauri/Cargo.toml
(cd app && flutter build linux --release)
cp src-tauri/target/release/sak-linux app/build/linux/x64/release/bundle/sak-backend
scripts/make-appimage.sh
```

### Where results go

Outputs are written **next to the AppImage, never inside it**:
`squirrel/`, `Firmware X.X.X/`, `renxpack_extracted_nsp/`, `nroforwarder/`,
`extracted_save_*`, `SwitchTools.log`, `switchtools.json`. Split/merge of
XCI writes next to the parts by default, or to the picked USB stick.
Merging and splitting ask first before overwriting an existing result.

### Portable folder layout

```text
SWITCH_TOOLS/
  SwitchTools.AppImage   # Flutter app + sak-backend (Rust) sidecar inside
  bin/                   # native helpers: hactool, 4nxci, renxpack,
                         # hacbrewpack, hptnacp, squirrel wrapper + data
                         # (fw_nca_mapping.csv, nro_fw_*, licenses) + your keys
  NSC_BUILDER/           # squirrel (ztools) + portable venv with nsz/zstd stack
```

Optional logo override: a `custom/` folder next to the AppImage with
`NintendoLogo.png` and/or `StartupMovie.gif` replaces the bundled forwarder assets.

## How it works

```mermaid
flowchart LR
  UI["Flutter app<br/>(app/)"] -->|"JSON lines<br/>stdin/stdout"| BE["sak-backend<br/>(Rust, src-tauri/)"]
  BE -->|"same argv as SAK"| BIN["bin/ helpers"]
  BE --> SQ["squirrel<br/>(NSC_BUILDER venv)"]
```

- The Flutter frontend (`app/lib/main.dart`) reproduces SAK's feature set,
  messages and confirmations, and talks to the Rust backend over a small
  JSON-lines protocol (`src-tauri/src/bridge.rs`): progress events stream
  back while a job runs, then one `done` result.
- The backend (`src-tauri/src/`: `core`, `tools`, `runner`, `ops`, `nro`)
  builds the exact helper invocation SAK used and discovers the output the
  same way (including publishing decompress results next to their input).
- `scripts/build-tools.sh` compiles the five C/C++ helpers from source
  (hactool pinned to `3121a5b`, the SAK-era revision; The-4n's repos via faithful
  mirrors), extracts the data files from official SAK v0.7.14, and builds a
  portable `NSC_BUILDER/py/venv` with `nsz` + patches for Python 3.11+
  (`IntEnum.__str__`, `cls` → `clear`, no 87 MB DB auto-download).
- `scripts/make-appimage.sh` packs the Flutter bundle plus the `sak-backend`
  sidecar with the official `appimagetool` (runs FUSE-less via
  `APPIMAGE_EXTRACT_AND_RUN=1`).
- Full per-tool source URLs, binary names and quirks: [`bin/README.txt`](bin/README.txt).

## Troubleshooting

| Symptom | Fix |
|---------|-----|
| `Missing: …` from `setup.sh` | Install the [Requirements](#requirements) for your distro |
| `FAIL: flutter not found` | Install the Flutter SDK and put `flutter` on PATH |
| `FAIL appimage: mksquashfs missing` | `squashfs-tools` (Arch) / `squashfs-tools` (apt) |
| `failed to run bin/squirrel` / pip errors | Network needed once for the venv; delete `NSC_BUILDER/py/venv` and re-run `setup.sh` |
| `backend não encontrado` / `sak-backend` missing | Rebuild: `setup.sh` copies the backend into the bundle; for dev runs set `SAK_BACKEND` |
| `must be 32 hex digits` | [34-digit key quirk](#keys): strip the trailing `00` |
| FAT32 option greyed / `mkfs.vfat` fails | Install `dosfstools` + polkit; close anything using the device before formatting |
| `Free space is too low` | SAK's own gate: needs the input's size + 100 MB free in the target |

Build logs for helpers: `/tmp/sak-build-<name>.log`. App log: `SwitchTools.log`
next to the AppImage.

## Credits

Original SAK (Switch Army Knife): **dezem** (https://github.com/dezem/SAK — archived, read-only since Jul 2023).
Helpers: SciresM (hactool), The-4n (4NXCI, reNXpack), rlaphoenix (hacBrewPack),
46620/hacpack (hptnacp), julesontheroad (NSC_BUILDER), `nsz` maintainers, and the
mirror maintainers. Per-tool licenses in `bin/*_LICENSE`.

Unofficial port, maintained by luciano for Linux. You'll need your own legally
dumped keys, firmware and games — none are included in this repo.
