#!/bin/sh
# Build the fixtures of this directory from locals.c, parts.c, labels.c and
# globals.c:
# - locals_gcc.so, parts_gcc.so, labels_gcc.so and globals_gcc.so (gcc 13.3) with
#   `./build.sh gcc`;
# - locals.dll, parts.dll, globals.dll and pieces.dll (pieces.c; MSVC 14.50, cl.exe 19.50, x64, under Wine with
#   msvc-wine), without a PDB, with `./build.sh msvc`, MSVC's bin/x64 on PATH and
#   WINEPREFIX set. The callees come from an import library made of
#   callees.def.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for name in locals parts labels globals; do
        gcc-13 -O2 -fPIC -shared -nostdlib -fno-stack-protector \
            -fcf-protection=none -Wl,--build-id=none \
            -o "${name}_gcc.so" "$name.c"
    done
    strip parts_gcc.so labels_gcc.so
    ;;
msvc)
    lib /nologo /machine:x64 /def:callees.def /out:callees.lib
    for name in locals parts globals pieces; do
        cl /nologo /O2 /GS- /MD /LD /Brepro "$name.c" "/Fe:$name.dll" \
            /link /Brepro callees.lib
        rm -f "$name.obj" "$name.lib" "$name.exp"
    done
    rm -f callees.lib callees.exp
    ;;
esac
