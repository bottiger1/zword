#!/bin/sh
# Builds ends.so, slots.so, slots-stripped.so, slots-nortti.so, arrays.so,
# zeros-nortti.so, parts.so, stream.so, inside.so, biased-0.so and biased-1.so
# (x86-64 ELF: g++ 13, gold), and arrays.dll, names.dll, parts.dll, next.dll,
# merged.dll and indexed.dll (x86-64 PE: MSVC cl under Wine, CL_EXE).
# Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$here"
gcc() {
    name=$1
    shift
    "${CXX:-g++-13}" -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections \
        -fno-exceptions -fuse-ld=gold -Wl,-x -Wl,-soname,"$name" -o "$out/$name" "$@"
}
# Local symbols left out.
gcc ends.so ends.cpp
gcc slots.so slots.cpp
gcc slots-stripped.so -s slots.cpp
gcc slots-nortti.so -fno-rtti slots.cpp
gcc arrays.so -fno-rtti -s arrays.cpp
gcc zeros-nortti.so -fno-rtti zeros.cpp
gcc stream.so stream.cpp
gcc inside.so inside.cpp
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for part in 1 2; do
    rtti=$([ $part = 1 ] && echo -fno-rtti || echo -frtti)
    "${CXX:-g++-13}" -O2 -fPIC -fvisibility=hidden $rtti -DPART=$part -c -o "$tmp/$part.o" parts.cpp
done
gcc parts.so -s "$tmp/1.o" "$tmp/2.o"
for first in 0 1; do
    for part in 1 2; do
        "${CXX:-g++-13}" -O2 -fPIC -fvisibility=hidden -DFIRST=$first -DPART=$part -c \
            -o "$tmp/$part.o" biased.cpp
    done
    gcc "biased-$first.so" -s "$tmp/1.o" "$tmp/2.o"
done
cp arrays.cpp names.cpp parts.cpp next.cpp indexed.cpp "$tmp/"
cd "$tmp"
WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /Od /GS- /GR- /MD /LD arrays.cpp >&2
WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /O2 /GS- /GR /MD /LD names.cpp >&2
for part in 1:- 2:; do
    WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /c /O2 /GS- "/GR${part#*:}" /MD "/DPART=${part%:*}" \
        "/Foparts${part%:*}.obj" parts.cpp >&2
done
WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /MD /LD parts1.obj parts2.obj /Feparts.dll >&2
cl() {
    WINEDEBUG=-all "${CL_EXE:-cl}" /nologo /O2 /GS- /MD "$@" >&2
}
cl /c /GR /DPART=1 /Fotyped.obj next.cpp
cl /c /GR- /DPART=2 /Fonext.obj next.cpp
cl /c /GR- /DPART=2 /DMADE /Fomade.obj next.cpp
cl /LD typed.obj next.obj /Fenext.dll
cl /LD typed.obj made.obj /Femerged.dll /link /MERGE:.rdata=.data
cl /c /GR /DPART=1 /Foclass.obj indexed.cpp
cl /c /GR /DPART=2 /Foarray.obj indexed.cpp
cl /LD class.obj array.obj /Feindexed.dll
cp arrays.dll names.dll parts.dll next.dll merged.dll indexed.dll "$out/"
