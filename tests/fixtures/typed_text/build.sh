#!/bin/sh
# typed.dll, typed.pdb: typed.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime; typed.so: by g++ 13. `build.sh msvc`
# needs MSVC's bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_text (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
case ${1:-all} in all | gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -s -o typed.so typed.cpp
    ;;
esac
case ${1:-all} in all | msvc)
    cl /nologo /c /O2 /GS- /Z7 /Brepro /TP typed.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /Brepro \
        /PDB:typed.pdb /PDBALTPATH:typed.pdb /OUT:typed.dll typed.obj
    rm -f typed.obj typed.lib typed.exp
    ;;
esac
