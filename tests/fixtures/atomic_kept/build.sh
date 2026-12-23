#!/bin/sh
# Builds the ELF images from kept.c with GCC 13 and, where cl is on the
# path, the DLL with MSVC (x64, `cl /O2`).
set -e
cd "$(dirname "$0")"
for level in O1 O2; do
    gcc-13 -$level -shared -fPIC -s -o kept_$level.so kept.c
done
if command -v cl > /dev/null; then
    cl /nologo /O2 /GS- /LD kept.c /Fekept.dll
    rm -f kept.obj kept.lib kept.exp
fi
