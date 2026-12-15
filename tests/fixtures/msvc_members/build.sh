#!/bin/sh
# members.dll, members.pdb: members.cpp built by MSVC 14.50 (cl.exe
# 19.50.35741, x64) under Wine with msvc-wine, without the C runtime.
# Run with MSVC's bin/x64 on PATH and WINEPREFIX set, from a copy of this
# directory at /tmp/zword-fixtures/msvc_members (the PDB records the
# object's path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /EHs-c- /Z7 /Brepro members.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro \
    /PDB:members.pdb \
    /PDBALTPATH:members.pdb /OUT:members.dll members.obj
rm -f members.obj members.lib members.exp
