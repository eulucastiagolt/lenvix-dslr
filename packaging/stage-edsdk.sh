#!/usr/bin/env bash
set -euo pipefail

platform=${1:?}
sdk=${2:?}
dest=${3:?}/lib/lenvix/edsdk
case "$platform" in
    windows)
        dir="$sdk/EDSDK_64/Dll"
        files=(EDSDK.dll EdsImage.dll)
        hashes=(2504ecdad15dbd4c141de3c43ea8c4e1b38d34e462a81b2d1b16b69cbbb11c98
                714a226306bdcda32639c4ca97957c4ef390f1c61e3aac20cc5f61b992ebeb40)
        ;;
    linux)
        dir="$sdk/EDSDK/Library/x86_64"
        files=(libEDSDK.so)
        hashes=(bb8c6e0523330f186822dd3336def7d7f46cc258dfb616dd3fe10dc8979060f9)
        ;;
    *) exit 2 ;;
esac
(
cd "$dir"
for i in "${!files[@]}"; do
    printf '%s  %s\n' "${hashes[i]}" "${files[i]}" | sha256sum -c -
done
)
mkdir -p "$dest"
for file in "${files[@]}"; do
    cp "$dir/$file" "$dest/"
done
