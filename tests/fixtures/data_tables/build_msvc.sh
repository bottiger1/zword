#!/bin/sh
# tables_EDIT.dll: tables.cpp built by MSVC 14.50 (cl.exe 19.50.35741, x64)
# under Wine with msvc-wine, with the static C runtime. Run with MSVC's
# bin/x64 on PATH and WINEPREFIX set, in a copy of this directory. No PDB is
# kept: the images have only their exports' names.
set -eu
cd "$(dirname "$0")"
for edit in BASE SHIFT VALUE GROW MOVE HANDLER NESTED SUM RUNTIME; do
    name=$(echo $edit | tr A-Z a-z)
    cl /nologo /c /O2 /GS- /EHsc /MD /DEDIT_$edit /Fotables.obj tables.cpp
    link /nologo /DLL /INCREMENTAL:NO /Brepro /OUT:tables_$name.dll tables.obj
done
for edit in 0 1; do
    cl /nologo /c /O2 /GS- /EHsc /MD /DEDIT=$edit /Foknown.obj known.cpp
    link /nologo /DLL /INCREMENTAL:NO /Brepro /OUT:known_$edit.dll known.obj
done
rm -f tables.obj tables_*.lib tables_*.exp known.obj known_*.lib known_*.exp
