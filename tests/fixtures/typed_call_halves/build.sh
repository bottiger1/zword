#!/bin/sh
# halves.dll, halves.pdb: halves.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, with runtime.cpp in place of the C runtime; halves.so:
# by g++ 13 with its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set.
# Run from a copy of this directory at /root/zb/w/imp9/fx/typed_call_halves
# (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
rm -f halves.pdb
gcc="g++-13 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fno-builtin-sin -fno-builtin-cos -fno-builtin-sinf"
$gcc -c -o runtime.o runtime.cpp
$gcc -g -shared -nostdlib -o halves.so halves.cpp runtime.o
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP halves.cpp
cl /nologo /c /O2 /GS- /Brepro /TP runtime.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:halves.pdb /PDBALTPATH:halves.pdb /OUT:halves.dll halves.obj runtime.obj
rm -f halves.obj runtime.obj runtime.o halves.lib halves.exp
