# Omen Control for Windows

Fan control for HP OMEN and Victus laptops, written in Rust. A Windows counterpart of
[DEATHLESSEVIL/Omen-Control](https://github.com/DEATHLESSEVIL/Omen-Control) (macOS).
Community project, not an HP product.

No kernel driver and no server. It calls the fan functions that the laptop's own
BIOS exposes to Windows through WMI (`root\wmi`, class `hpqBIntM`). That needs administrator rights.

> **Status: early.** Reported working on one laptop, an OMEN 16-wd0xxx. Start with Eco or Manual while you are at the laptop, and check
> that the measured speed follows the request.

## Use

1. Quit OMEN Gaming Hub; it sets the same fans.
2. Download `omen-control-setup-x.y.z.exe` from Releases and run it. It is not code-signed, so
   Windows SmartScreen may warn about an unknown publisher.
3. Choose a profile and press **Apply**. Nothing is written to the firmware before that.

| Profile | Fans |
| --- | --- |
| Auto | Firmware decides |
| Eco | 30% request, never below the firmware minimum |
| Manual | Separate CPU and GPU speed; 0% returns that fan to the firmware |
| Performance | Both at maximum. Power limits are not changed |
| Curve | Follows the hotter of CPU and GPU |

Closing the window keeps the app in the notification area. `omen-control.exe --demo` shows the app
with simulated readings on any PC.

## Supported boards

Settings > This laptop shows the board ID.

- `8C78` (OMEN 16-wf1xxx): the board the macOS project was tested on.
- Boards that the Linux `hp-wmi` driver controls with the same commands (list in `src/board.rs`).
- Other HP boards that answer the commands: read-only until you unlock them.
- Other manufacturers: nothing is called.

Temperatures come from the BIOS, ACPI thermal zones and the NVIDIA driver (NVML). The curve needs
both a CPU and a GPU reading, and on boards other than `8C78` the CPU sensor must be seen changing
once. AMD GPUs have no temperature reading, so Curve is not available with them.

## Updates

Once a day, and when you press **Check now** in Settings, the app asks GitHub for the latest release of
this repository. Nothing is installed until you press **Update now**. The installer must come from this
repository over HTTPS and match the SHA-256 that GitHub publishes for it. Whoever controls the GitHub
account controls the updates, so protect it with two-factor authentication.

## Publish a new version

1. Change `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, and commit.
2. `git tag v0.2.1 && git push origin main v0.2.1`

GitHub Actions builds the installer and publishes the release. The repository must be public, or
installed copies cannot see it. A fork updates from its own releases.

## Safety rules

- Requests are clamped to the minimum and maximum in the firmware's own fan table.
- At 90 °C both fans go to full speed until it cools below 80 °C. This applies to every profile except
  Auto, where the firmware is in charge.
- A fan that reports 0 RPM three times in a row, or any refused command, returns control to the firmware.
- Sleep and quitting hand the fans back. After a crash the firmware does so itself, about two minutes
  after the last keepalive.
- No EC access, power limits, clocks or voltage.

## Build

On Windows with the Rust toolchain:

```
cargo build --release
```

Cross-compile from Linux (needs `mingw-w64`):

```
rustup target add x86_64-pc-windows-gnu
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --target x86_64-pc-windows-gnu
```

`cargo test --lib` runs the fan policy tests on any system.

| File | Role |
| --- | --- |
| `src/controller.rs` | State machine; every firmware write goes through it |
| `src/policy.rs`, `board.rs`, `sensors.rs` | Profiles, limits, board list, sensor trust |
| `src/firmware.rs` | Fan commands and the simulator |
| `src/wmi.rs`, `platform.rs` | Windows calls |
| `src/worker.rs` | Background thread that polls every 3 seconds |
| `src/updater.rs`, `release.rs` | Updates from GitHub Releases |
| `installer/omen-control.nsi` | NSIS installer |
| `src/ui.rs`, `theme.rs`, `tray.rs` | Window and notification-area icon |

## Uninstall

Windows Settings > Apps > Omen Control > Uninstall. It returns the fans to Auto, removes the sign-in
task and asks whether to delete your settings.

## License

MIT, see `LICENSE`. Fan policy derived from Omen-Control (MIT). Protocol facts were checked against
Linux `hp-wmi.c` and OmenMon; no code was copied from them. No HP artwork is included.
