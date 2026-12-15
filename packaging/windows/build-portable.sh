#!/usr/bin/env bash
set -euo pipefail

if [[ ${MSYSTEM:-} != UCRT64 ]]; then
    echo "Run this script from the MSYS2 UCRT64 shell." >&2
    exit 1
fi

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
export LIBCLANG_PATH="${LIBCLANG_PATH:-$(cygpath -am /ucrt64/bin)}"
cargo build --locked --release --bin lenvix

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml)
name="Lenvix-v${version}-windows-x86_64"
out=dist
if [[ ${1:-} == --canon-local ]]; then
    name="$name-canon"
    out=target/private
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bundle="$work/$name"
mkdir -p "$bundle"/{bin,lib/lenvix/{camlibs,iolibs},share/glib-2.0/schemas,share/icons,i18n}

cp "${CARGO_TARGET_DIR:-target}/release/lenvix.exe" "$bundle/bin/"
bash packaging/windows/build-camera.sh "$bundle"
cp i18n/*.{mo,po} "$bundle/i18n/"
cp README.md "$bundle/"
if [[ $out == target/private ]]; then
    bash packaging/stage-edsdk.sh windows "$(cygpath -u "${2:?Expected Windows SDK root}")" "$bundle"
fi
cp -rL /ucrt64/share/icons/{Adwaita,AdwaitaLegacy,hicolor} "$bundle/share/icons/"
mkdir -p "$bundle/share/icons/hicolor/256x256/apps"
cp assets/io.github.eulucastiagolt.lenvix.png "$bundle/share/icons/hicolor/256x256/apps/"
cp /ucrt64/share/glib-2.0/schemas/gschemas.compiled "$bundle/share/glib-2.0/schemas/"

camlibs=$(pkg-config --dont-define-prefix --variable=driverdir libgphoto2)
iolibs=$(pkg-config --dont-define-prefix --variable=driverdir libgphoto2_port)
cp "$(cygpath -u "$camlibs")"/*.dll "$bundle/lib/lenvix/camlibs/"
cp "$(cygpath -u "$iolibs")"/*.dll "$bundle/lib/lenvix/iolibs/"
cp -r /ucrt64/lib/gdk-pixbuf-2.0 "$bundle/lib/"
find "$bundle/lib/gdk-pixbuf-2.0" -type f -name '*.a' -delete

queue=("$bundle/bin/lenvix.exe" "$bundle"/lib/lenvix/{camlibs,iolibs}/*.dll
       "$bundle"/lib/gdk-pixbuf-2.0/*/loaders/*.dll)
for ((i = 0; i < ${#queue[@]}; i++)); do
    imports=$(objdump -p "${queue[i]}" | awk '/DLL Name:/ {print tolower($NF)}')
    while IFS= read -r dll; do
        if [[ -f /ucrt64/bin/$dll && ! -f $bundle/bin/$dll ]]; then
            cp "/ucrt64/bin/$dll" "$bundle/bin/"
            queue+=("$bundle/bin/$dll")
        fi
    done <<< "$imports"
done

mkdir -p "$out"
archive="$(cygpath -aw "$out/$name.zip")"
stage="$(cygpath -aw "$work")"
windows_tar="$(cygpath -u "$WINDIR")/System32/tar.exe"
MSYS2_ARG_CONV_EXCL='*' "$windows_tar" -a -cf "$archive" -C "$stage" "$name"
printf '%s\n' "$out/$name.zip"
if [[ ${1:-} == --installer ]]; then
    makensis -V2 "-DBUNDLE=$(cygpath -aw "$bundle")" "-DOUTPUT=$(cygpath -aw "$out/$name-setup.exe")" "-DVERSION=$version" packaging/windows/installer.nsi
    printf '%s\n' "$out/$name-setup.exe"
fi
