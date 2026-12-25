#!/bin/sh
# calls.dll: calls.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime; calls.so: by g++ 13. Both have run-time
# type information and no debug information. MSVC needs its bin/x64 on PATH
# and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/stated_calls.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fvisibility=hidden -fno-plt \
    -fno-devirtualize-speculatively -s -o calls.so calls.cpp
cl /nologo /c /O2 /GR /GS- /Brepro /TP calls.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF /Brepro \
    /OUT:calls.dll calls.obj kernel32.lib
rm -f calls.obj calls.lib calls.exp
