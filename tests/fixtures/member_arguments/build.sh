#!/bin/sh
# calls.dll, calls.pdb: calls.cpp (/O2) built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime. calls.so: the same by
# g++ -O2 -g.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/member_arguments (PDB and DWARF record
# the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP calls.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /PDB:calls.pdb /PDBALTPATH:calls.pdb /OUT:calls.dll calls.obj
g++ -O2 -g -fPIC -shared -nostdlib -fcf-protection=none -fno-stack-protector \
    -Wl,--build-id=sha1 -o calls.so calls.cpp
