# Omen Control

See and control the fans of your HP OMEN or Victus laptop on Windows and Linux. A small, free alternative to OMEN Gaming Hub for people who only want the fans.

**[Download the latest version](https://github.com/iskrmv/omen-control/releases/latest)** for Windows 10 and 11, or Linux (64-bit)

![Omen Control showing both fans and the fan curve](docs/screenshot.png)

## What you can do

- See the speed of both fans, the CPU and GPU temperature, and the last minute as a chart
- Pick a fan profile, set each fan by hand, or draw your own fan curve
- Switch profiles from the icon next to the clock, or automatically when you plug in or unplug
- Choose from seven colour themes, each in dark and light. **Tokyo Night** is flat and square, and the default on Linux
- Read the fans and switch profiles from a status bar or a script (Linux)
- Update the app with one click

![Four of the themes: Ember, Glacier, Orchid and Moss](docs/themes.png)

![The Tokyo Night theme](docs/tokyo-night.png)

## Will it work on my laptop?

This is an early version. So far it is confirmed on one laptop, an **OMEN 16-wd0xxx** with Windows. The Linux version is new and has not been confirmed on a real laptop yet.

**On Windows**

| Your laptop | What to expect |
| --- | --- |
| HP OMEN or Victus on the supported list | Should work. The Linux driver controls the fans of these models in the same way |
| Another HP laptop | You may see the readings. Fan control stays locked until you unlock it yourself |
| Any other brand | Does not work |

The curve needs an NVIDIA GPU, because AMD GPU temperatures are not read on Windows yet.

**On Linux**

The app uses the `hp-wmi` driver that is part of the kernel, so the kernel decides what is possible:

| Your kernel | What to expect |
| --- | --- |
| 7.0 or newer, and the driver knows your model | All profiles. Newer kernels know more models, and some set both fans together |
| Anything else with an HP gaming laptop | Usually Auto and Performance |

The app tells you which one applies under **Settings > This laptop**.

Did it work on yours, or not? [Open an issue](https://github.com/iskrmv/omen-control/issues) with your model and the file from **Settings > Save diagnostics**. The file contains no serial numbers or user names. Reports like this are how the list grows.

## Install

Get the file for your system from the [latest release](https://github.com/iskrmv/omen-control/releases/latest):

| System | File | How to install |
| --- | --- | --- |
| Windows | `omen-control-setup-….exe` | Run it |
| Debian, Ubuntu, Mint | `omen-control_…_amd64.deb` | `sudo apt install ./omen-control_*.deb` |
| Fedora | `omen-control-….x86_64.rpm` | `sudo dnf install ./omen-control-*.rpm` |
| Arch and relatives | `omen-control-…-x86_64.pkg.tar.zst` | `sudo pacman -U omen-control-*.pkg.tar.zst` |
| Any Linux, without installing | `omen-control-…-x86_64.AppImage` | `chmod +x` it and run it |
| Any other Linux | `omen-control-…-linux-x86_64.tar.gz` | Unpack it and run `sudo ./install.sh` |

Then:

1. Close other programs that control the fans, such as OMEN Gaming Hub on Windows or CoolerControl on Linux.
2. Start Omen Control, choose a profile and press **Apply**. Until then the app only reads and changes nothing.

The first time, start with Eco while you are at the laptop and check that the fan speed moves to the target.

On Windows, a warning about an unknown publisher may appear, because the installer is not code-signed. The SHA-256 of the file is in the release notes if you want to check it.

## Profiles

| Profile | What the fans do |
| --- | --- |
| Auto | The laptop decides, as it does without this app |
| Eco | Run at about 30%, or the lowest speed the laptop allows |
| Manual | Run at the speed you set for each fan |
| Performance | Run at full speed. CPU and GPU power limits stay the same |
| Curve | Follow the temperature along the curve you draw |

## Is it safe?

The app uses the fan functions in HP's own BIOS, on Linux through the kernel's driver. It installs no driver, and does not touch voltage, clock speeds or power limits.

- The speed always stays between the minimum and maximum that the laptop itself reports.
- At 90 °C both fans go to full speed until it cools below 80 °C. In Auto, the laptop handles this itself.
- If a fan stops reporting its speed, the laptop takes over again.
- The laptop also takes over when you quit and when it goes to sleep. After a crash it takes about two minutes on Windows. On Linux a small watchdog does it at once.

You use it at your own risk, as with any tool that controls hardware.

## Questions

**Why does it ask for administrator rights?**
On Windows, only administrators can call the BIOS functions that control the fans. On Linux, the app itself runs as a normal user, and only a small helper that sets the fan speed runs as root. The packages allow that without a password for whoever sits at the laptop. The AppImage asks for your password when you first apply a profile.

**I closed the window. Is it still running?**
Yes, so your profile stays active. Open it again from its icon next to the clock, or by starting it again. Choose Quit from the icon to stop it and return the fans to Auto. On Linux, Quit is also in Settings.

**How do I start it with Hyprland, Sway or i3?**
These do not read the usual autostart entries. Add `omen-control --background` to the startup commands in their configuration.

**Can my status bar show the fans?**
On Linux, yes. These commands talk to the running app:

| Command | What it does |
| --- | --- |
| `omen-control --status` | Prints fan speeds, temperatures and the profile as one line of JSON |
| `omen-control --profile eco` | Switches the profile: `auto`, `eco`, `manual`, `performance` or `curve` |

**What about the OMEN key?**
On Windows it can open the app. On Linux the app leaves it alone, so you can use it for a shortcut of your own.

**Does it go online?**
Only to GitHub, once a day, to see if there is a new version. Nothing is installed until you press **Update now**. The Windows version and the AppImage update themselves. For the other Linux packages, the button opens the download page. You can turn the check off in Settings.

**Can I try it without an HP laptop?**
Yes. Run `omen-control --demo` to see the app with simulated readings.

**How do I remove it?**
Windows: Settings > Apps > Omen Control > Uninstall. Linux: quit it, then remove the package `omen-control` with your package manager, or run `sudo ./install.sh --remove` if you used the .tar.gz.

## For developers

Written in Rust. [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) explains how to build it, how the code is organised and how to publish a release.

## Credits

The fan logic is based on [Omen-Control for macOS](https://github.com/DEATHLESSEVIL/Omen-Control). The Linux `hp-wmi` driver and [OmenMon](https://github.com/OmenMon/OmenMon) helped to confirm how the BIOS functions work; no code was copied from them.

[MIT License](LICENSE). This is a community project. It is not made or supported by HP.
