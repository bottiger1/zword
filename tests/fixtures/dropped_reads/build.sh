#!/bin/sh
# dropped_reads_o2.so and _os.so: dropped_reads.cpp built by g++ 13 with its
# DWARF; dropped_reads.dll, .pdb: by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/dropped_reads (the PDB records the path).
set -eu
cd "$(dirname "$0")"
for o in 2 s; do
    g++-13 -O$o -g -fdebug-prefix-map="$PWD"=. -fPIC -shared \
        -o dropped_reads_o$o.so dropped_reads.cpp
done
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP dropped_reads.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:dropped_reads.pdb \
    /PDBALTPATH:dropped_reads.pdb /OUT:dropped_reads.dll dropped_reads.obj
rm -f dropped_reads.obj dropped_reads.lib dropped_reads.exp
