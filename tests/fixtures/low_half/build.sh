#!/bin/sh
# Builds low_half_{o1,o2}.dll from low_half.cpp: MSVC 14.50 (cl.exe 19.50, x64,
# under Wine with msvc-wine), with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
for level in 1 2; do
    cl /nologo /O$level /GS- /GR- /LD /Brepro low_half.cpp /Fe:low_half_o$level.dll \
        /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF
done
rm -f low_half.obj low_half_o?.lib low_half_o?.exp
