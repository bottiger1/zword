#!/bin/sh
# indexed.dll: MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine, without the
# C runtime; MSVC needs its bin/x64 on PATH and WINEPREFIX set. indexed.so: GCC
# 13.3.0 (Ubuntu 24.04), linked to its libraries for what a handler calls.
set -eu
cd "$(dirname "$0")"
ml64 /nologo /c ../typed_arguments/chkstk.asm
cl /nologo /c /O2 /GS- /GR- /Brepro /TP indexed.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /OUT:indexed.dll indexed.obj chkstk.obj
g++ -O2 -fPIC -shared -nostartfiles -fno-stack-protector \
    -s -o indexed.so indexed.cpp
