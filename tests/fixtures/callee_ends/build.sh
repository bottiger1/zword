#!/bin/sh
# build.sh gcc: ends.so (g++ 13.3.0), without a symbol table.
# build.sh msvc: ends.dll by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine. Run with MSVC's bin/x64 on PATH and WINEPREFIX set,
# from a fresh copy of this directory.
# Two translation units, no link-time optimization: the callers know nothing
# of the functions they call.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for name in ends callers; do
        g++ -Os -fno-toplevel-reorder -fPIC -fcf-protection=none -fvisibility=hidden -c $name.cpp -o $name.o
    done
    g++ -shared -nostdlib -Wl,--build-id=none -o ends.so ends.o callers.o
    nm ends.so > ends.map
    strip ends.so
    rm -f ends.o callers.o
    ;;
msvc)
    for name in ends callers; do cl /nologo /c /O1 /GS- /Brepro $name.cpp; done
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
        /MAP:ends.map /OUT:ends.dll ends.obj callers.obj
    rm -f ends.obj callers.obj ends.lib ends.exp
    ;;
esac
