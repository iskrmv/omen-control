# Development

## Build

On Windows with the Rust toolchain:

```
cargo build --release
```

Cross-compile from Linux. Needs `mingw-w64`, and `nsis` for the installer:

```
rustup target add x86_64-pc-windows-gnu
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --target x86_64-pc-windows-gnu
makensis -DVERSION=0.4.0 \
  -DEXE="$PWD/target/x86_64-pc-windows-gnu/release/omen-control.exe" \
  -DOUT="$PWD/omen-control-setup-0.4.0.exe" installer/omen-control.nsi
```

`cargo test --lib` runs the fan policy tests on any system. `omen-control.exe --demo` runs the app with simulated hardware.

## How it talks to the laptop

Windows exposes HP's BIOS functions through WMI: namespace `root\wmi`, class `hpqBIntM`. The app uses only the fan and temperature commands listed in `src/firmware.rs`. It does not access the embedded controller.

Manual control ends by itself about 120 seconds after the last keepalive, which the app sends every 30 seconds. That is why a crash cannot leave the fans stuck.

Every firmware write goes through the state machine in `src/controller.rs`. Please keep it that way, and add a test for any new rule.

Temperatures come from the BIOS, ACPI thermal zones and the NVIDIA driver (NVML). Some ACPI sensors are stuck at one value, so a CPU sensor may drive the curve only after it has been seen changing. Board `8C78` is exempt, because its sensor is known to be good.

## Supported boards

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
| `src/wmi.rs`, `platform.rs` | Windows calls |
| `src/worker.rs` | Background thread that polls every 3 seconds |
| `src/updater.rs`, `release.rs` | Updates from GitHub Releases |
| `src/ui.rs`, `controls.rs`, `theme.rs`, `tray.rs` | Window, controls, themes and notification-area icon |
| `src/glass.rs`, `motion.rs` | Glass shader (OpenGL 3.3, flat shapes without it) and spring animation |
| `installer/omen-control.nsi` | NSIS installer |

## Publish a release

1. Change `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and commit.
2. Tag it with the same number and push both, for example:

   ```
   git tag v0.4.1
   git push origin main v0.4.1
   ```

GitHub Actions builds the installer and publishes the release. If you create the release by hand on the website, the workflow keeps your text, and adds the installer only if it is missing.

Installed copies look for the latest release of the repository that built them, so a fork updates from itself. The repository has to be public. The installer file must be named `omen-control-setup-<version>.exe`.

The updater accepts an installer only from this repository, over HTTPS, and only if it matches the SHA-256 that GitHub publishes for it. Whoever controls the GitHub account controls the updates, so protect it with two-factor authentication.
