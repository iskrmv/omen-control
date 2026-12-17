#!/bin/sh
# Installs Omen Control from the .tar.gz on any distribution.
#   sudo ./install.sh            install or update
#   sudo ./install.sh --remove   uninstall
# Use the .deb, .rpm or Arch package instead if there is one for your system.
set -eu

cd "$(dirname "$0")"
bin=/usr/local/bin/omen-control
lib=/usr/local/lib/omen-control
share=/usr/local/share
policy=/usr/share/polkit-1/actions/io.github.iskrmv.omen-control.policy

if [ "$(id -u)" -ne 0 ]; then
    echo "Run it as root: sudo ./install.sh" >&2
    exit 1
fi

if [ "${1:-}" = "--remove" ]; then
    rm -f "$bin" "$policy" "$share/applications/omen-control.desktop" \
        "$share/icons/hicolor/256x256/apps/omen-control.png"
    rm -rf "$lib"
    echo "Omen Control was removed. Your settings stay in ~/.config/omen-control."
    exit 0
fi

if [ -e /usr/lib/omen-control/package ]; then
    echo "Omen Control is already installed as a package. Remove that first." >&2
    exit 1
fi

# To a new file first, so that a running copy does not block the update.
put() {
    install -D -o root -g root -m "$1" "$2" "$3.new"
    mv -f "$3.new" "$3"
}
put 755 usr/bin/omen-control "$bin"
put 755 usr/lib/omen-control/omen-control-helper "$lib/omen-control-helper"
put 644 usr/share/applications/omen-control.desktop "$share/applications/omen-control.desktop"
put 644 usr/share/icons/hicolor/256x256/apps/omen-control.png \
    "$share/icons/hicolor/256x256/apps/omen-control.png"
sed "s|/usr/lib/omen-control/|$lib/|" \
    usr/share/polkit-1/actions/io.github.iskrmv.omen-control.policy > policy.tmp
if ! put 644 policy.tmp "$policy" 2>/dev/null; then
    echo "The polkit rule could not be installed, so the app will ask for a password."
fi
rm -f policy.tmp

command -v pkexec >/dev/null || echo "Install polkit (pkexec) as well. Fan control needs it."
echo "Omen Control is installed. Start it from the app menu, or run: omen-control"
