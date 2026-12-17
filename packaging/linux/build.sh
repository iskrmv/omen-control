#!/bin/bash
# Builds every Linux download into dist/:
#   packaging/linux/build.sh <version>
# Needs cargo-zigbuild with zig, nfpm, appimagetool and its runtime file.
# zig links against an old glibc, so the result also runs on older systems.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$1
target=x86_64-unknown-linux-gnu
out=$PWD/dist
work=$PWD/build/linux
: "${NFPM:=nfpm}" "${APPIMAGETOOL:=appimagetool}" "${APPIMAGE_RUNTIME:?path of runtime-x86_64}"

cargo zigbuild --release --locked --target "$target.2.28"

rm -rf "$work"
mkdir -p "$work/kind" "$out"
sh packaging/linux/stage.sh "$work/root" "target/$target/release" "$version"

name() {
    case $1 in
        deb) echo "omen-control_${version}_amd64.deb" ;;
        rpm) echo "omen-control-$version-1.x86_64.rpm" ;;
        archlinux) echo "omen-control-$version-1-x86_64.pkg.tar.zst" ;;
    esac
}
for kind in deb rpm archlinux; do
    echo "$kind" > "$work/kind/$kind"
    VERSION=$version KIND=$kind envsubst '$VERSION $KIND' \
        < packaging/linux/nfpm.yaml > "$work/nfpm-$kind.yaml"
    "$NFPM" package -f "$work/nfpm-$kind.yaml" -p "$kind" -t "$out/$(name "$kind")"
done

folder=omen-control-$version-linux-x86_64
mkdir "$work/$folder"
cp -r "$work/root/usr" LICENSE "$work/$folder/"
install -m755 packaging/linux/install.sh "$work/$folder/"
tar -C "$work" --owner=0 --group=0 -czf "$out/$folder.tar.gz" "$folder"

app=$work/AppDir
cp -r "$work/root" "$app"
cp "target/$target/release/omen-control-helper" "$app/usr/bin/" # next to the app
rm -rf "$app/usr/lib/omen-control" "$app/usr/share/polkit-1"
install -m755 packaging/linux/AppRun "$app/AppRun"
cp packaging/linux/omen-control.desktop "$app/"
cp assets/icon.png "$app/omen-control.png"
ln -s omen-control.png "$app/.DirIcon"
ARCH=x86_64 "$APPIMAGETOOL" --no-appstream --runtime-file "$APPIMAGE_RUNTIME" \
    "$app" "$out/omen-control-$version-x86_64.AppImage"
ls -l "$out"
