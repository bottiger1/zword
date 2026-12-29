#!/bin/sh
# lanes.dll: lanes.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime; lanes.so and pair.so: by g++ 13. MSVC needs its
# bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/gathered_lanes.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -s -o lanes.so lanes.cpp
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -o pair.so pair.cpp
cl /nologo /c /O2 /GS- /Brepro /TP lanes.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro /OUT:lanes.dll lanes.obj
rm -f lanes.obj lanes.lib lanes.exp
