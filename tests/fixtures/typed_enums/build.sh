#!/bin/sh
# enums.dll, enums.pdb: enums.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; enums.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /root/zb/w/imp9/fx/typed_enums (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fvisibility=hidden -fno-exceptions -g -shared -nostdlib -o enums.so enums.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP enums.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:enums.pdb /PDBALTPATH:enums.pdb /OUT:enums.dll enums.obj
rm -f enums.obj enums.lib enums.exp
