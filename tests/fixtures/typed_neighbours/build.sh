#!/bin/sh
# n1.dll, n1.pdb to n5: neighbours.cpp with each CASE built by MSVC 14.50
# (cl.exe, x64) under Wine with msvc-wine, without the C runtime; n1.so to
# n5.so: by g++ 13 with their DWARF. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_neighbours (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Brepro /TP plain.cpp
g++-13 -O2 -fPIC -c -o plain.o plain.cpp
for case in 1 2 3 4 5; do
    plain=
    [ $case != 4 ] || plain=plain
    g++-13 -O2 -g -DCASE=$case -fPIC -shared -nostdlib -fno-exceptions -o n$case.so \
        ${plain:+plain.o} neighbours.cpp
    cl /nologo /c /O2 /GS- /Z7 /Brepro /TP /DCASE=$case /Fon$case.obj neighbours.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
        /Brepro /PDB:n$case.pdb /PDBALTPATH:n$case.pdb /OUT:n$case.dll ${plain:+plain.obj} n$case.obj
    rm -f n$case.obj n$case.lib n$case.exp
done
rm -f plain.obj plain.o
