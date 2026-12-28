#!/bin/sh
# unnamed.dll and unnamed-od.dll with their PDBs: unnamed.cpp built by MSVC 14.50
# (cl.exe, x64, /O2 and /Od) under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_unnamed (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
# The linker would go on from an old PDB.
rm -f *.pdb
for name in unnamed unnamed-od; do
    case $name in *-od) level=/Od ;; *) level=/O2 ;; esac
    cl /nologo /c $level /GS- /Z7 /Brepro /TP /Fo$name.obj unnamed.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
        /OPT:NOICF /OPT:NOREF /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
done
rm -f *.obj *.lib *.exp
