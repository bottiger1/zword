#!/bin/sh
# tables.dll: tables.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime, and with neither debug information nor
# RTTI; tables.so: by g++ 13, the same. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/stated_tables.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti -fvisibility=hidden \
    -fno-devirtualize-speculatively -s -o tables.so tables.cpp
cl /nologo /c /O2 /GR- /GS- /Brepro /TP tables.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF /Brepro \
    /OUT:tables.dll tables.obj
rm -f tables.obj tables.lib tables.exp
