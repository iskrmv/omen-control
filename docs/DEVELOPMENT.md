# Development

## Build

On Windows or Linux with the Rust toolchain:

```
cargo build --release
```

`cargo test --lib` runs the fan policy tests on any system. `omen-control --demo` runs the app with simulated hardware.

All Linux packages at once, into `dist/`. The comment in the script lists the tools it needs:

```
packaging/linux/build.sh 0.5.0
```

Windows installer, cross-compiled on Linux. Needs `mingw-w64` and `nsis`:

```
rustup target add x86_64-pc-windows-gnu
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --bin omen-control --target x86_64-pc-windows-gnu
makensis -DVERSION=0.5.0 \
  -DEXE="$PWD/target/x86_64-pc-windows-gnu/release/omen-control.exe" \
  -DOUT="$PWD/dist/omen-control-setup-0.5.0.exe" installer/omen-control.nsi
```

The feature `test-hooks` replaces `/sys` and the update server for tests. Never release a build that has it: the root helper would trust the environment.

## How it talks to the laptop

Every fan request goes through the state machine in `src/controller.rs`. Please keep it that way, and add a test for any new rule.

### Windows

Windows exposes HP's BIOS functions through WMI: namespace `root\wmi`, class `hpqBIntM`. The app uses only the fan and temperature commands listed in `src/firmware.rs`. It does not access the embedded controller.

Manual control ends by itself about 120 seconds after the last keepalive, which the app sends every 30 seconds. That is why a crash cannot leave the fans stuck.

Temperatures come from the BIOS, ACPI thermal zones and the NVIDIA driver (NVML). Some ACPI sensors are stuck at one value, so a CPU sensor may drive the curve only after it has been seen changing. Board `8C78` is exempt, because its sensor is known to be good.

### Linux

The kernel driver `hp-wmi` appears as a hwmon device called `hp`. `src/hwmon.rs` translates the same commands into its files:

- `pwm1_enable`: 0 full speed, 1 manual, 2 automatic. Exists on most OMEN and Victus laptops.
- `pwm1`, since Linux 7.0, and `pwm2`, added later: the speed as a share of the maximum. Only for boards in the driver's list. Board `8BA9`, for example, was added in 7.3.

The driver repeats a manual request every 90 seconds by itself. Fans would therefore stay manual forever after a crash. That is why only `omen-control-helper` writes to these files. It runs as root through polkit, knows four commands, and consists of two processes. Each of them returns the fans to automatic when the app or the other process is gone.

The driver does not report the maximum speed. The app works it out from `fan1_input` and `pwm1`, which show the same speed in two units.

Wayland has no hidden windows, so closing the window ends it, and `main.rs` opens a new one when needed.

## Supported boards

This list matters on Windows only. On Linux, the kernel driver has its own.

The list is in `src/board.rs`.

- `8C78` (OMEN 16-wf1xxx): the board the macOS project was tested on.
- Boards that the Linux `hp-wmi` driver controls with the same commands.
- Other HP boards start read-only and can be unlocked by the user.
- Other manufacturers are never written to.

## Source files

| File | Role |
| --- | --- |
| `src/controller.rs` | Decides what is sent to the firmware |
| `src/policy.rs`, `board.rs`, `sensors.rs` | Profiles, speed limits, board list, sensor checks |
| `src/firmware.rs` | Fan commands and the simulator |
| `src/hwmon.rs`, `src/bin/omen-control-helper.rs` | Fans on Linux, and the part that runs as root |
| `src/windows/`, `src/linux/` | System calls, tray icon and updates. Both folders offer the same functions |
| `src/worker.rs` | Background thread that polls every 3 seconds |
| `src/updater.rs`, `release.rs` | Updates from GitHub Releases |
| `src/linux/remote.rs` | `--status` and `--profile`, answered by the running copy over its socket |
| `src/ui.rs`, `controls.rs`, `theme.rs` | Window, controls and themes |
| `src/glass.rs`, `motion.rs` | Glass shader (OpenGL 3.3, flat shapes without it) and spring animation |
| `installer/` | Windows installer (NSIS) |
| `packaging/linux/` | deb, rpm, Arch package, AppImage and .tar.gz |

## Publish a release

1. Change `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and commit.
2. Tag it with the same number and push both, for example:

   ```
   git tag v0.5.1
   git push origin main v0.5.1
   ```

GitHub Actions builds the files for Windows and Linux and publishes the release. If you create the release by hand on the website, the workflow keeps your text and files, and adds only what is missing.

Installed copies look for the latest release of the repository that built them, so a fork updates from itself. The repository has to be public. The updater recognises the files by their names, so do not rename them.

The updater accepts a file only from this repository, over HTTPS, and only if it matches the SHA-256 that GitHub publishes for it. Whoever controls the GitHub account controls the updates, so protect it with two-factor authentication.
