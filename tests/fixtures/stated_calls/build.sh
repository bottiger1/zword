#!/bin/sh
# *.dll: each source built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime; *.so: by g++ 13. Both have run-time
# type information and no debug information. MSVC needs its bin/x64 on PATH
# and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/stated_calls.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for name in calls names pure; do
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fvisibility=hidden -fno-plt \
        -fno-devirtualize-speculatively -s -o $name.so $name.cpp
    cl /nologo /c /O2 /GR /GS- /Brepro /TP $name.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF /Brepro \
        /OUT:$name.dll $name.obj kernel32.lib
    rm -f $name.obj $name.lib $name.exp
done
