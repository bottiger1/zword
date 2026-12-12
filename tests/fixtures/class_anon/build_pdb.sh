#!/bin/sh
# anon_pqr.dll and anon_pqr.pdb (x86-64 PE: MSVC cl under Wine, /O2 /GR,
# /OPT:REF /OPT:ICF): anon_p.cpp and anon_q.cpp with /Zi, anon_r.cpp without.
# Set CL_EXE and LINK_EXE to the compiler and linker (default cl, link).
# The PE build is not reproducible (its header has a time stamp).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
cd "$out"
CL_EXE="${CL_EXE:-cl}"
LINK_EXE="${LINK_EXE:-link}"
for unit in anon_p anon_q; do
    WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /c /Zi /Fd"$unit.pdb" "$here/$unit.cpp"
done
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /c "$here/anon_r.cpp"
WINEDEBUG=-all "$LINK_EXE" /nologo /DLL /DEBUG:FULL /OPT:REF /OPT:ICF \
    anon_p.obj anon_q.obj anon_r.obj /OUT:anon_pqr.dll /PDB:anon_pqr.pdb
rm -f anon_p.obj anon_q.obj anon_r.obj anon_p.pdb anon_q.pdb anon_pqr.lib anon_pqr.exp anon_pqr.ilk
