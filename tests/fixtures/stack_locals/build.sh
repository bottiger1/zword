#!/bin/sh
# Build the fixtures of this directory from locals.c:
# - locals_gcc.so (gcc 13.3) with `./build.sh gcc`;
# - locals.dll (MSVC 14.50, cl.exe 19.50, x64, under Wine with msvc-wine),
#   without a PDB, with `./build.sh msvc`, MSVC's bin/x64 on PATH and
#   WINEPREFIX set. The callees come from an import library made of
#   callees.def.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc-13 -O2 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o locals_gcc.so locals.c
    ;;
msvc)
    lib /nologo /machine:x64 /def:callees.def /out:callees.lib
    cl /nologo /O2 /GS- /MD /LD /Brepro locals.c /Fe:locals.dll \
        /link /Brepro callees.lib
    rm -f locals.obj locals.lib locals.exp callees.lib callees.exp
    ;;
esac
