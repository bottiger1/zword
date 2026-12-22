#!/bin/sh
# build.sh gcc: exits.so (g++ 13.3.0).
# build.sh msvc: exits.dll by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine, without the C runtime. Run with MSVC's bin/x64 on PATH
# and WINEPREFIX set, from a fresh copy of this directory.
# Two translation units, no link-time optimization: the callers know nothing
# of the functions they call.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for name in exits callers; do
        g++ -O2 -fPIC -fcf-protection=none -fvisibility=hidden -c $name.cpp -o $name.o
    done
    g++ -shared -nostdlib -Wl,--build-id=none -o exits.so exits.o callers.o
    rm -f exits.o callers.o
    ;;
msvc)
    lib /nologo /def:outside.def /machine:x64 /out:outside.lib
    for name in exits callers; do cl /nologo /c /O2 /GS- /Brepro $name.cpp; done
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
        /MAP:exits.map /OUT:exits.dll exits.obj callers.obj outside.lib
    rm -f exits.obj callers.obj outside.lib outside.exp exits.lib exits.exp
    ;;
esac
