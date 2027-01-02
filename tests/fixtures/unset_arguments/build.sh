#!/bin/sh
# unset_o1.dll and unset_o2.dll: unset.cpp (/O1, /O2) built by MSVC 14.50
# (cl.exe, x64) under Wine with msvc-wine, without the C runtime. MSVC needs
# its bin/x64 on PATH and WINEPREFIX set. unset.so: unset_sysv.cpp built by
# g++ 14 for x86-64. merged.dll: merged.cpp, built as unset_o2.dll.
# results.so, descriptor.so, labels.so and declared.so: contracts.cpp,
# each with one of its parts.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for level in 1 2; do
    cl /nologo /c /O$level /GS- /GR- /Brepro /TP unset.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
        /Brepro /OUT:unset_o$level.dll unset.obj
done
cl /nologo /c /O2 /GS- /GR- /Brepro /TP merged.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF /Brepro \
    /OUT:merged.dll merged.obj
rm -f merged.obj merged.lib merged.exp
rm -f unset.obj unset_o?.lib unset_o?.exp
g++-14 -O2 -fno-rtti -fno-plt -fPIC -fvisibility=protected -shared -nostdlib \
    -Wl,--build-id=none -s -o unset.so unset_sysv.cpp
part() {
    name=$1 define=$2
    shift 2
    g++-14 "$@" -D$define -w -fno-rtti -fPIC -fvisibility=protected -shared -nostdlib \
        -Wl,--build-id=none -s -o $name.so contracts.cpp
}
part results RESULTS -O2
part descriptor DESCRIPTOR -O2 -mtls-dialect=gnu2
part labels LABELS -O1
part declared DECLARED -O2
