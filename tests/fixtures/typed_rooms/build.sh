#!/bin/sh
# rooms.dll, rooms.pdb: rooms.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime; rooms.so: by g++ 13 with its DWARF;
# rooms_lines.so, rooms_lines0.so: with `-g1`, whose functions have no types,
# at -O2 and -O0. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a
# copy of this directory at /tmp/zword-fixtures/typed_rooms (the PDB records
# the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
gcc="g++-13 -fPIC -fno-exceptions -fno-stack-protector -shared -nostdlib"
$gcc -O2 -g -o rooms.so rooms.cpp
$gcc -O2 -g1 -o rooms_lines.so rooms.cpp
$gcc -O0 -g1 -o rooms_lines0.so rooms.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP rooms.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:rooms.pdb /PDBALTPATH:rooms.pdb \
    /OUT:rooms.dll rooms.obj
rm -f rooms.obj rooms.lib rooms.exp
