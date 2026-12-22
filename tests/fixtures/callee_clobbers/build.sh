#!/bin/sh
# build.sh gcc: clobbers.so (g++ 13.3.0).
# build.sh msvc: clobbers.dll by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine. Run with MSVC's bin/x64 on PATH and WINEPREFIX set,
# from a fresh copy of this directory.
# `atoll` is the C runtime's; `one` and `two` are imports of the program's
# own library, which is not built.
# `large.cpp` is compiled with GCC's large code model.
# Separate translation units, no link-time optimization: the callers know nothing
# of the functions they call.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for name in clobbers handler callers; do
        g++ -O2 -fPIC -fcf-protection=none -fvisibility=hidden -fno-builtin -mtls-dialect=gnu2 \
            -c $name.cpp -o $name.o
    done
    g++ -O2 -fPIC -fcf-protection=none -fvisibility=hidden -mcmodel=large -c large.cpp -o large.o
    g++ -shared -nostdlib -Wl,--build-id=none -o clobbers.so clobbers.o large.o handler.o callers.o -lstdc++ -lc
    rm -f clobbers.o large.o handler.o callers.o
    ;;
msvc)
    lib /nologo /def:outside.def /machine:x64 /out:outside.lib
    for name in clobbers large handler callers; do cl /nologo /c /O2 /EHs /GS- /Brepro $name.cpp; done
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
        /MAP:clobbers.map /OUT:clobbers.dll clobbers.obj large.obj handler.obj callers.obj \
        outside.lib ucrt.lib vcruntime.lib libvcruntime.lib libcmt.lib
    rm -f clobbers.obj large.obj handler.obj callers.obj outside.lib outside.exp clobbers.lib clobbers.exp
    ;;
esac
