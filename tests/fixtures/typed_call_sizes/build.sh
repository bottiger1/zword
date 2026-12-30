#!/bin/sh
# sizes.dll, sizes.pdb: sizes.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime,
# with runtime.cpp in its place; sizes.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /root/zb/w/imp9/fx/typed_call_sizes (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
rm -f sizes.pdb
g++-13 -O2 -fPIC -fno-rtti -fvisibility=hidden -fno-exceptions -g -shared -nostdlib -o sizes.so sizes.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP sizes.cpp
cl /nologo /c /O2 /GS- /Brepro /TP runtime.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:sizes.pdb /PDBALTPATH:sizes.pdb /OUT:sizes.dll sizes.obj runtime.obj
rm -f sizes.obj runtime.obj sizes.lib sizes.exp
