#!/bin/sh
# Builds proofs.so (x86-64 ELF: g++ 11.4, hidden visibility, stripped, gold
# with --icf=all) and
# proofs.dll (x86-64 PE: MSVC cl 14.50 under Wine, /OPT:ICF) from
# proofs.cpp. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
CL_EXE="${CL_EXE:-cl}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
g++ -O2 -fPIC -shared -fvisibility=hidden -s -ffunction-sections -fno-exceptions \
    -fno-devirtualize-speculatively \
    -fuse-ld=gold -Wl,--icf=all -Wl,-soname,proofs.so \
    -o "$out/proofs.so" "$here/proofs.cpp"
cd "$tmp"
cp "$here/proofs.cpp" .
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /LD proofs.cpp /link /OPT:REF /OPT:ICF
cp proofs.dll "$out/"
