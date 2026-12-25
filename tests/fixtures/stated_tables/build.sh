#!/bin/sh
# tables.dll and checked.dll: tables.cpp and checked.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime, and with neither debug information nor
# RTTI; the .so files: by g++ 13, the same. MSVC needs its bin/x64 on PATH and
# WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/stated_tables.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for name in tables checked; do
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti -fvisibility=hidden \
        -fno-devirtualize-speculatively -s -o $name.so $name.cpp
    cl /nologo /c /O2 /GR- /GS- /Brepro /TP $name.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF /Brepro \
        /OUT:$name.dll $name.obj
    rm -f $name.obj $name.lib $name.exp
done
