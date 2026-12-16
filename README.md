# Omen Control

See and control the fans of your HP OMEN or Victus laptop on Windows. A small, free alternative to OMEN Gaming Hub for people who only want the fans.

**[Download the latest version](https://github.com/iskrmv/omen-control/releases/latest)** for 64-bit Windows 10 and 11

![Omen Control showing both fans and the fan curve](docs/screenshot.png)

## What you can do

- See the speed of both fans, the CPU and GPU temperature, and the last minute as a chart
- Pick a fan profile, set each fan by hand, or draw your own fan curve
- Switch profiles from the icon next to the clock, or automatically when you plug in or unplug
- Choose from six colour themes, each in dark and light
- Update the app with one click

![Four of the themes: Ember, Glacier, Orchid and Moss](docs/themes.png)

## Will it work on my laptop?

This is an early version. So far it is confirmed on one laptop, an **OMEN 16-wd0xxx**.

| Your laptop | What to expect |
| --- | --- |
| HP OMEN or Victus on the supported list | Should work. The Linux driver controls the fans of these models in the same way |
| Another HP laptop | You may see the readings. Fan control stays locked until you unlock it yourself |
| Any other brand | Does not work |

The app tells you which one applies under **Settings > This laptop**. The curve needs an NVIDIA GPU, because AMD GPU temperatures are not read yet.

Did it work on yours, or not? [Open an issue](https://github.com/iskrmv/omen-control/issues) with your model and the file from **Settings > Save diagnostics**. The file contains no serial numbers or user names. Reports like this are how the list grows.

## Install

1. Close OMEN Gaming Hub. It controls the same fans, and the two would work against each other.
2. Download `omen-control-setup` from the [latest release](https://github.com/iskrmv/omen-control/releases/latest) and run it.
3. Choose a profile and press **Apply**. Until then the app only reads and changes nothing.

The first time, start with Eco while you are at the laptop and check that the fan speed moves to the target.

Windows may warn about an unknown publisher, because the installer is not code-signed. The SHA-256 of the file is in the release notes if you want to check it.

## Profiles

| Profile | What the fans do |
| --- | --- |
| Auto | The laptop decides, as it does without this app |
| Eco | Run at about 30%, or the lowest speed the laptop allows |
| Manual | Run at the speed you set for each fan |
| Performance | Run at full speed. CPU and GPU power limits stay the same |
| Curve | Follow the temperature along the curve you draw |

## Is it safe?

The app uses the fan functions in HP's own BIOS. It installs no driver, and does not touch voltage, clock speeds or power limits.

- The speed always stays between the minimum and maximum that the laptop itself reports.
- At 90 °C both fans go to full speed until it cools below 80 °C. In Auto, the laptop handles this itself.
- If a fan stops reporting its speed, the laptop takes over again.
- The laptop also takes over when you quit, when it goes to sleep, and about two minutes after a crash.

You use it at your own risk, as with any tool that controls hardware.

## Questions

**Why does it ask for administrator rights?**
Windows allows only administrators to call the BIOS functions that control the fans.

**I closed the window. Is it still running?**
Yes, next to the clock, so your profile stays active. Right-click the icon and choose Quit to stop it and return the fans to Auto.

**Does it go online?**
Only to GitHub, once a day, to see if there is a new version. Nothing is installed until you press **Update now**. You can turn the check off in Settings.

**Can I try it without an HP laptop?**
Yes. Run `omen-control.exe --demo` to see the app with simulated readings.

**How do I remove it?**
Windows Settings > Apps > Omen Control > Uninstall. The fans return to Auto.

## For developers

Written in Rust. [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) explains how to build it, how the code is organised and how to publish a release.

## Credits

The fan logic is based on [Omen-Control for macOS](https://github.com/DEATHLESSEVIL/Omen-Control). The Linux `hp-wmi` driver and [OmenMon](https://github.com/OmenMon/OmenMon) helped to confirm how the BIOS functions work; no code was copied from them.

[MIT License](LICENSE). This is a community project. It is not made or supported by HP.
