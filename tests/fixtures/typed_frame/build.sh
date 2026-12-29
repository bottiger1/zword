#!/bin/sh
# frame_o{d,1,2}.dll and .pdb: frame.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; frame_o{0,2}.so: by g++ 13
# with its DWARF; shared_o{d,1,2} and shared_o{0,1,2}.so: shared.cpp the same
# way; packed_o0.so: shared.cpp by g++ -O0 with the stack protector;
# hard_o0.so and part_o0.so: hard.cpp, see there; bindings_od.dll and .pdb:
# bindings.cpp by the same MSVC, as C++17. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from
# a copy of this directory at /tmp/zword-fixtures/typed_frame (the PDB records
# the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for level in 0 1 2; do
    g++-13 -O$level -g -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        '-D__forceinline=inline __attribute__((always_inline))' '-D__declspec(x)=__attribute__((x))' \
        -Dnoinline=__noinline__ '-Ddllexport=visibility("default")' \
        -o shared_o$level.so shared.cpp
done
g++-14 -w -O0 -g -fPIC -shared -nostdlib -fhardened '-DATT=extern "C"' -o hard_o0.so hard.cpp
g++-13 -w -O0 -g -fPIC -shared -nostdlib -fno-stack-protector \
    '-DATT=extern "C" __attribute__((optimize("O2")))' -o part_o0.so hard.cpp
g++-13 -O0 -g -fPIC -shared -nostdlib -fno-exceptions -fstack-protector-strong \
    '-D__forceinline=inline __attribute__((always_inline))' '-D__declspec(x)=__attribute__((x))' \
    -Dnoinline=__noinline__ '-Ddllexport=visibility("default")' \
    -o packed_o0.so shared.cpp
for level in 0 2; do
    g++-13 -O$level -g -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -o frame_o$level.so frame.cpp
done
for file in frame shared; do
    for level in d 1 2; do
        name=${file}_o$level
        cl /nologo /c /O$level /GS- /Z7 /Brepro /TP $file.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
            /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $file.obj
        rm -f $file.obj $name.lib $name.exp
    done
done
name=bindings_od
cl /nologo /c /Od /GS- /std:c++17 /Z7 /Brepro /TP bindings.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll bindings.obj
rm -f bindings.obj $name.lib $name.exp
