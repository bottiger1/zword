#!/bin/sh
# anon_fold.dll and anon_fold.pdb (x86-64 PE: MSVC cl under Wine, /O2 /GR,
# /OPT:REF /OPT:ICF, every unit /Zi): anon_s.cpp and anon_t.cpp, whose
# Cell::take bodies fold, and anon_u.cpp and anon_v.cpp, whose Node::peek
# (non-virtual) and Node::pick (virtual) fold.
# Set CL_EXE and LINK_EXE to the compiler and linker (default cl, link).
# The PE build is not reproducible (its header has a time stamp).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
CL_EXE="${CL_EXE:-cl}"
LINK_EXE="${LINK_EXE:-link}"
for unit in anon_s anon_t anon_u anon_v; do
    WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /c /Zi /Fd"$unit.pdb" "$here/$unit.cpp"
done
WINEDEBUG=-all "$LINK_EXE" /nologo /DLL /DEBUG:FULL /OPT:REF /OPT:ICF \
    anon_s.obj anon_t.obj anon_u.obj anon_v.obj /OUT:anon_fold.dll /PDB:anon_fold.pdb
rm -f anon_s.obj anon_t.obj anon_u.obj anon_v.obj anon_s.pdb anon_t.pdb anon_u.pdb anon_v.pdb
rm -f anon_fold.lib anon_fold.exp anon_fold.ilk
