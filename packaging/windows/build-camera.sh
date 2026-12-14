#!/usr/bin/env bash
set -euo pipefail
out="$1"
mkdir -p "$out"
g++ -std=c++17 -Wall -O2 -shared -static -s packaging/windows/camera.cpp -o "$out/LenvixCamera.dll" -lstrmiids -lole32 -luuid
cp packaging/windows/{camera.ps1,Install-Camera.cmd,Remove-Camera.cmd} "$out/"
