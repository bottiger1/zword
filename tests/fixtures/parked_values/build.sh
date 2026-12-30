#!/bin/sh
# Build the images of this directory from parked.c, kept_o0.so and
# kept_od.dll from kept.c, and above.so from above.c, without optimisation:
# - gcc_o2.so, gcc_o0.so, kept_o0.so and above.so (gcc 13) with `./build.sh gcc`;
# - msvc_o2.dll, msvc_od.dll and kept_od.dll (MSVC cl.exe, x64, under Wine with msvc-wine,
#   no PDB) with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in 2 0; do
        gcc-13 -O$level -fPIC -shared -fvisibility=hidden -ffp-contract=off \
            -fno-stack-protector -fno-stack-clash-protection -fcf-protection=none \
            -Wl,--build-id=none -o gcc_o$level.so parked.c
    done
    for name in kept_o0:kept above:above; do
        gcc-13 -O0 -fPIC -shared -fvisibility=hidden -fno-stack-protector \
            -fno-stack-clash-protection -fcf-protection=none -Wl,--build-id=none \
            -o "${name%:*}.so" "${name#*:}.c"
    done
    ;;
msvc)
    cl /nologo /O2 /MD /LD /GS- /Brepro parked.c /Fe:msvc_o2.dll /link /Brepro
    cl /nologo /Od /MD /LD /GS- /Brepro parked.c /Fe:msvc_od.dll /link /Brepro
    cl /nologo /Od /MD /LD /GS- /Brepro kept.c /Fe:kept_od.dll /link /Brepro
    rm -f kept.obj kept_od.lib kept_od.exp parked.obj msvc_o2.lib msvc_o2.exp msvc_od.lib msvc_od.exp
    ;;
esac
