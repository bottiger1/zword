#!/bin/sh
# own.so: own.cpp by g++ 13.3.0 (x86-64), stripped. own.dll: by MSVC 14.50
# (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime.
# Run with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -std=c++17 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fcf-protection=none \
    -fno-stack-protector -fno-exceptions -fno-asynchronous-unwind-tables -s -o own.so own.cpp
cl /nologo /c /std:c++17 /O2 /GS- /EHs-c- /Brepro own.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro /OUT:own.dll own.obj
rm -f own.obj own.lib own.exp
