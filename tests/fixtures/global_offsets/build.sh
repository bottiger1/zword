#!/bin/sh
# Builds table.dll from table.cpp: MSVC 14.50 (cl.exe 19.50, x64, under Wine
# with msvc-wine), with `./build.sh msvc`, MSVC's bin/x64 on PATH and
# WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
msvc)
    cl /nologo /O1 /GS- /LD /Brepro table.cpp /Fe:table.dll /link \
        /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF
    rm -f table.obj table.lib table.exp
    ;;
esac
