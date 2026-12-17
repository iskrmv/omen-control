#!/bin/sh
# Lays out the installed files: stage.sh <root> <folder with binaries> <version>
set -eu
root=$1 bin=$2 version=$3
here=$(dirname "$0")
id=io.github.iskrmv.omen-control
install -Dm755 "$bin/omen-control" "$root/usr/bin/omen-control"
install -Dm755 "$bin/omen-control-helper" "$root/usr/lib/omen-control/omen-control-helper"
install -Dm644 "$here/omen-control.desktop" "$root/usr/share/applications/omen-control.desktop"
install -Dm644 "$here/../../assets/icon.png" "$root/usr/share/icons/hicolor/256x256/apps/omen-control.png"
install -Dm644 "$here/$id.policy" "$root/usr/share/polkit-1/actions/$id.policy"
install -Dm644 "$here/../../LICENSE" "$root/usr/share/licenses/omen-control/LICENSE"
mkdir -p "$root/usr/share/metainfo"
sed "s/@VERSION@/$version/; s/@DATE@/$(date -u +%F)/" "$here/$id.metainfo.xml" \
    > "$root/usr/share/metainfo/$id.metainfo.xml"
chmod 644 "$root/usr/share/metainfo/$id.metainfo.xml"
