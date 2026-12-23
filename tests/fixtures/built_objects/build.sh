#!/bin/sh
# gcc-O0.so, gcc-O2.so: built.cpp built by g++ 13.3.0 (x86-64), stripped.
# typed-O0.so, typed-O2.so: typed.cpp by the same, with its symbols.
# msvc-Od.dll, msvc-O2.dll: the same by MSVC 14.50 (cl.exe 19.50.35741, x64)
# under Wine with msvc-wine, without the C runtime. Run with MSVC's bin/x64 on
# PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for o in O0 O2; do
    g++ -std=c++17 -$o -fPIC -shared -nostdlib -fvisibility=hidden \
        -fcf-protection=none -fno-stack-protector -fno-exceptions \
        -fno-asynchronous-unwind-tables -s -o gcc-$o.so built.cpp
    g++ -std=c++17 -$o -fPIC -shared -nostdlib -fcf-protection=none \
        -fno-stack-protector -fno-exceptions -fno-asynchronous-unwind-tables \
        -o typed-$o.so typed.cpp
done
for o in Od O2; do
    cl /nologo /c /std:c++17 /$o /GS- /EHs-c- /Brepro /Fobuilt.obj built.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
        /OUT:msvc-$o.dll built.obj
    rm -f built.obj msvc-$o.lib msvc-$o.exp
done
