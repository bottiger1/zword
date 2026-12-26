#!/bin/sh
# signed.so: built by g++ 13; signed.dll: by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH
# and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fvisibility=hidden -fno-tree-vectorize -shared -nostdlib \
    -Wl,--build-id=none -o signed.so signed.cpp
cl /nologo /c /O2 /GS- /Brepro /Fosigned.obj signed.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:signed.dll signed.obj
rm -f signed.obj signed.lib signed.exp
# The same two compilers, with their debug information (quotients.pdb; DWARF
# in quotients.so).
g++-13 -O2 -g -gno-record-gcc-switches -ffile-prefix-map="$here=." -fPIC \
    -fvisibility=hidden -fno-tree-vectorize -shared -nostdlib \
    -Wl,--build-id -o quotients.so quotients.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /Foquotients.obj quotients.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /DEBUG:FULL /PDB:quotients.pdb /PDBALTPATH:quotients.pdb \
    /OUT:quotients.dll quotients.obj
rm -f quotients.obj quotients.lib quotients.exp
