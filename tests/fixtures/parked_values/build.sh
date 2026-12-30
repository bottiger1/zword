#!/bin/sh
# Build the images of this directory from parked.c, kept_o0.so and
# kept_od.dll from kept.c without optimisation, and waits_gcc.so and
# waits_msvc.dll from waits.cpp, and chosen_*.so and chosen_msvc_*.dll from
# chosen.cpp:
# - gcc_o2.so and gcc_o0.so (gcc 13) with `./build.sh gcc`;
# - msvc_o2.dll and msvc_od.dll (MSVC cl.exe, x64, under Wine with msvc-wine,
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
    gcc-13 -O0 -fPIC -shared -fvisibility=hidden -fno-stack-protector \
        -fno-stack-clash-protection -fcf-protection=none -Wl,--build-id=none \
        -o kept_o0.so kept.c
    g++-13 -O2 -std=c++17 -fPIC -shared -fvisibility=hidden -fno-stack-protector \
        -fno-stack-clash-protection -fcf-protection=none -Wl,--build-id=none \
        -o waits_gcc.so waits.cpp
    for level in 1 2 3 s; do
        g++-13 -O$level -std=c++17 -fPIC -shared -fvisibility=hidden -fno-stack-protector \
            -fno-stack-clash-protection -fcf-protection=none -Wl,--build-id=none \
            -o chosen_o$level.so chosen.cpp
    done
    ;;
msvc)
    cl /nologo /O2 /MD /LD /GS- /Brepro parked.c /Fe:msvc_o2.dll /link /Brepro
    cl /nologo /Od /MD /LD /GS- /Brepro parked.c /Fe:msvc_od.dll /link /Brepro
    cl /nologo /Od /MD /LD /GS- /Brepro kept.c /Fe:kept_od.dll /link /Brepro
    cl /nologo /O2 /MD /LD /GS- /std:c++17 /Brepro waits.cpp /Fe:waits_msvc.dll /link /Brepro
    for level in 1 2; do
        cl /nologo /O$level /MD /LD /GS- /std:c++17 /Brepro chosen.cpp /Fe:chosen_msvc_o$level.dll /link /Brepro
    done
    rm -f chosen.obj chosen_msvc_o1.lib chosen_msvc_o1.exp chosen_msvc_o2.lib chosen_msvc_o2.exp waits.obj waits_msvc.lib waits_msvc.exp kept.obj kept_od.lib kept_od.exp parked.obj msvc_o2.lib msvc_o2.exp msvc_od.lib msvc_od.exp
    ;;
esac
