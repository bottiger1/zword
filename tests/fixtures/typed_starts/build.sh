#!/bin/sh
# starts.dll, starts.pdb: starts.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; starts.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_starts (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o starts.so starts.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP starts.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:starts.pdb /PDBALTPATH:starts.pdb /OUT:starts.dll starts.obj
rm -f starts.obj starts.lib starts.exp
