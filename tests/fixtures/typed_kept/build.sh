#!/bin/sh
# kept.dll, kept.pdb: kept.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; kept.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_kept (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o kept.so kept.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP kept.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:kept.pdb /PDBALTPATH:kept.pdb /OUT:kept.dll kept.obj
rm -f kept.obj kept.lib kept.exp
