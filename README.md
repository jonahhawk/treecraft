# Treecraft

A fast disk space analyzer for Windows (with Linux and macOS support), written in Rust.

Status: MVP plus the MFT scanner. Scans folders and drives in parallel, shows an expandable tree
with sizes and percentages, a treemap or sunburst chart, and lets you reveal or delete items. Run as administrator
on Windows, it reads the NTFS file table directly and scans a whole drive in about 2 seconds.
See [PLAN.md](PLAN.md) for the roadmap and measurements, and [spec/](spec/) for the feature
specs.

There are no prebuilt downloads yet; build it from source (see [Building](#building)).

## Using it

Desktop app:

```
cargo run --release -p tc-gui                    # pick a drive or type a folder
cargo run --release -p tc-gui -- D:\projects     # scan a folder on startup
```

After `cargo build --release` the app is `target/release/treecraft(.exe)`.

- Click a folder to show it in the treemap; double-click (or click the arrow) to expand it.
- In the treemap, click to find an item in the tree, double-click to zoom into a folder, and use
  ⬆ Up to zoom out.
- Switch the chart between Treemap and Sunburst at the top right. In the sunburst, each ring is
  one level deeper; click the centre to go up.
- Right-click for Show in file manager, Copy path and Delete to Recycle Bin (the Trash on Linux
  and macOS).
- Switch between logical Size and Allocated (on-disk) size in the toolbar.
- On Windows, **Run as admin** restarts with administrator rights. Scans of local NTFS drives
  then read the file table (MFT) directly, which is much faster than listing every folder.

Command line (`target/release/treecraft-cli(.exe)`):

```
treecraft-cli scan C:\Users --depth 2 --top 10
treecraft-cli scan D:\ --json --depth 3 > report.json
treecraft-cli scan . --scanner portable --allocated --errors
treecraft-cli scan C:\ --low-priority                # leave the CPU to other programs
treecraft-cli scan C:\ --scanner mft                 # read the MFT (administrator terminal only)
treecraft-cli --help
```

## Scanners

`--scanner auto` (the default, and Auto in the app) picks the fastest one available.

| Scanner | Where | Notes | All of C:\ (1.5M entries) |
|---|---|---|---|
| `mft` | Windows, administrator, local NTFS | Reads the file table in large sequential reads; falls back to `win32` on any error | 1.95 s |
| `win32` | Windows | One listing call per folder; real allocated sizes, hard links counted once, cloud files never downloaded | 6.7 s |
| `portable` | Everywhere | Standard library walker; on Linux and macOS also counts hard links once | 9.2 s |

Times are warm-cache medians on the development machine; details are in [PLAN.md](PLAN.md).

## Platforms

| | Windows | Linux / macOS |
|---|---|---|
| App and command line | ✓ | ✓ |
| Scanner | `mft`, `win32`, `portable` | `portable` |
| Drive picker | All drives | `/` (type any other path) |
| Run as admin | ✓ | — |
| Delete | Recycle Bin | Trash |

CI builds and tests on all three. The app has been used by hand on Windows only so far.

## Layout

| Path | Purpose |
|---|---|
| `crates/tc-model` | Arena-based file tree and size aggregation |
| `crates/tc-scan` | Scanner trait and portable parallel walker |
| `crates/tc-scan-win` | Windows scanners (Win32 enumeration and MFT; USN later) and drive list |
| `crates/tc-ntfs` | Pure NTFS structure parser, fuzzed |
| `crates/tc-analysis` | Treemap and sunburst layouts; later extensions, age, top-N, search, duplicates |
| `crates/tc-snapshot` | Snapshot format and diffing (milestone M6) |
| `crates/tc-export` | CSV / JSON / XLSX / HTML export (milestone M6) |
| `crates/tc-cli` | `treecraft-cli` command-line tool |
| `crates/tc-gui` | `treecraft` desktop app (egui) |
| `tools/gen-tree` | Deterministic test-tree generator |
| `tools/gen-icon` | Renders the app icon into `crates/tc-gui/assets` |
| `fuzz/` | `cargo-fuzz` targets for the NTFS parser |

## Building

Needs Rust (stable, pinned in `rust-toolchain.toml`). On Windows, also the Visual Studio C++
build tools. On Linux, the GUI needs a few system libraries:

```
sudo apt-get install libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Then:

```
cargo build --workspace --release
cargo test --workspace
```

Build on the platform you want to run it on. A macOS build needs a Mac, or the macOS runner in
GitHub Actions.

The MFT tests (`crates/tc-scan-win/tests/mft.rs`) compare the MFT and Win32 scanners and only
run in an administrator terminal; otherwise they skip themselves.

Generate a test tree:

```
cargo run -p gen-tree -- scratch/tree1 --seed 1 --depth 4 --fanout 4
```

Fuzz the NTFS parser (needs nightly Rust and `cargo install cargo-fuzz`; on Windows, first add
the folder containing Visual Studio's `clang_rt.asan_dynamic-x86_64.dll` to `PATH`):

```
cargo +nightly fuzz run ntfs_record -- -max_total_time=300
cargo +nightly fuzz run ntfs_runlist -- -max_total_time=120
```

## CI

GitHub Actions runs on every push to `main` and every pull request: `cargo fmt`, `clippy` and
the tests on Windows, Linux and macOS; `cargo-deny` (licenses and security advisories); and a
90-second fuzz run of the NTFS parser.

## Benchmarks and diagnostics

```
cargo run --release -p tc-scan-win --example scan_bench -- C:\Users      # all scanners (mft when elevated)
cargo run --release -p tc-scan-win --example mft_diff -- C:\             # where the MFT and Win32 scanners differ (elevated)
cargo run --release -p tc-scan-win --example volume_read_cost -- C       # raw volume read speed (elevated)
cargo run --release -p tc-scan-win --example volume_access -- C          # which volume queries this user may run
cargo run --release -p tc-scan-win --example open_cost -- C:\Users       # cost of opening directories
cargo run --release -p tc-scan-win --example rel_open -- C:\Users        # full-path vs parent-relative opens
cargo run --release -p tc-gui --example frame_bench -- C:\Users 16 low   # GUI frames, 1M rows, during a scan
```

Results on the development machine are in [PLAN.md](PLAN.md) under Progress.

## License

MIT. See [LICENSE](LICENSE).
