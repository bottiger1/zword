#!/bin/sh
# objects_o{d,2}.dll and .pdb: objects.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; objects_o{0,2}.so: by g++ 13
# with its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from
# a copy of this directory at /tmp/zword-fixtures/typed_objects (the PDB records
# the path).
# notes_o{d,2}.dll and .pdb: notes.cpp with debug information and notes_lib.cpp
# without, by the same compiler.
# mirrors_o2.dll and .pdb: mirrors.cpp by the same compiler; waits_o2: waits.cpp;
# once_o{d,2}: once.cpp, and once_o2.so by g++. leaves_o2: leaves.cpp.
# reads_o1.dll and .pdb: reads.cpp by the same compiler; reads_o1.so: by g++ 13.
# names_o1.dll, .pdb and .so: names.cpp by the same two; copies_o1.so: copies.cpp by g++ 13.
# pads_o{1,2}.so and pads_o2.dll: pads.cpp by both; faults_o2.dll: faults.cpp by MSVC.
# carry_o1.dll and .pdb: carry.cpp by the same compiler; carry_o2.so: by g++ 13;
# ranges_o1 and ranges_o2.so: ranges.cpp likewise.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for level in 0 2; do
    g++-13 -O$level -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -o objects_o$level.so objects.cpp
done
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-stack-protector \
    -o once_o2.so once.cpp
for name in carry ranges; do
    g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions \
        -fno-stack-protector -o ${name}_o2.so $name.cpp
    cl /nologo /c /O1 /GS- /Z7 /Brepro /TP $name.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
        /Brepro /PDB:${name}_o1.pdb /PDBALTPATH:${name}_o1.pdb /OUT:${name}_o1.dll $name.obj
    rm -f $name.obj ${name}_o1.lib ${name}_o1.exp
done
g++-13 -O1 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-stack-protector \
    -fno-rtti -o reads_o1.so reads.cpp
cl /nologo /c /O1 /GS- /GR- /Z7 /Brepro /TP reads.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:reads_o1.pdb /PDBALTPATH:reads_o1.pdb /OUT:reads_o1.dll reads.obj
rm -f reads.obj reads_o1.lib reads_o1.exp
for name in names copies; do
    g++-13 -O1 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions \
        -fno-stack-protector -fno-rtti -o ${name}_o1.so $name.cpp
done
cl /nologo /c /O1 /GS- /GR- /Z7 /Brepro /utf-8 /TP names.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:names_o1.pdb /PDBALTPATH:names_o1.pdb /OUT:names_o1.dll names.obj
rm -f names.obj names_o1.lib names_o1.exp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP mirrors.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:mirrors_o2.pdb /PDBALTPATH:mirrors_o2.pdb /OUT:mirrors_o2.dll mirrors.obj
rm -f mirrors.obj mirrors_o2.lib mirrors_o2.exp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP leaves.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:leaves_o2.pdb /PDBALTPATH:leaves_o2.pdb /OUT:leaves_o2.dll leaves.obj
rm -f leaves.obj leaves_o2.lib leaves_o2.exp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP waits.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
    /Brepro /PDB:waits_o2.pdb /PDBALTPATH:waits_o2.pdb /OUT:waits_o2.dll waits.obj
rm -f waits.obj waits_o2.lib waits_o2.exp
for level in d 2; do
    name=objects_o$level
    cl /nologo /c /O$level /GS- /GR /Z7 /Brepro /TP objects.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
        /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll objects.obj
    rm -f objects.obj $name.lib $name.exp
    name=notes_o$level
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP notes.cpp
    cl /nologo /c /O$level /GS- /Brepro /TP notes_lib.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
        /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll notes.obj notes_lib.obj
    rm -f notes.obj notes_lib.obj $name.lib $name.exp
    name=once_o$level
    cl /nologo /c /O$level /GS- /Z7 /Brepro /TP once.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF \
        /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll once.obj
    rm -f once.obj $name.lib $name.exp
done
# The two with exceptions take the runtime's handlers from its DLL.
for level in 1 2; do
    g++-13 -O$level -g -fPIC -fvisibility=hidden -shared -o pads_o$level.so pads.cpp
done
for name in pads faults; do
    cl /nologo /c /O2 /GS- /EHsc /MD /Z7 /Brepro /TP $name.cpp
    link /nologo /DLL /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:REF /Brepro \
        /PDB:${name}_o2.pdb /PDBALTPATH:${name}_o2.pdb /OUT:${name}_o2.dll $name.obj
    rm -f $name.obj ${name}_o2.lib ${name}_o2.exp
done
