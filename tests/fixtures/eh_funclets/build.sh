#!/bin/sh
# The test images: built by MSVC 14.50 (cl.exe 19.50, x64) under Wine with
# msvc-wine, no PDB. Each linker map (`.map`) lists the functions and the
# funclets MSVC emitted. Run with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
# build NAME SOURCE LINK_FLAGS COMPILER_FLAGS...
build() {
    name=$1 source=$2 link=$3
    shift 3
    # shellcheck disable=SC2086
    cl /nologo /EHs /MD /LD /GS- "$@" /Brepro $source.cpp \
        /Fe:$name.dll /link /Brepro /MAP:$name.map $link
    rm -f $source.obj $name.lib $name.exp
}
# The FH4 tables (the default) and the FH3 tables (`/d2FH4-`).
build funclets_fh4 funclets "" /O2
build funclets_fh3 funclets "" /O2 /d2FH4-
build funclets_o1 funclets "" /O1 /d2FH4-
# One INT3 before the destructor, and none; each with an edited destructor.
for edit in 0 1; do
    build leaf_pad1_$edit leaf "/OPT:REF /OPT:NOICF" /O2 /d2FH4- /DPAD=4 /DEDIT=$edit
    build leaf_pad0_$edit leaf "/OPT:REF /OPT:NOICF" /O2 /d2FH4- /DPAD=5 /DEDIT=$edit
done
build delay delay "/DELAYLOAD:user32.dll delayimp.lib user32.lib" /O2
for edit in 0 1; do
    build breaks_$edit breaks "/OPT:NOICF" /O2 /DEDIT=$edit
done
# A profile-guided build: instrumented, run once, then linked with the
# profile. The edited copies use the profile of the first. PGO_TOOLS is the
# directory of pgort140.dll and pgodb140.dll.
work=$(mktemp -d -p "$here")
cp cold.cpp "$PGO_TOOLS/pgort140.dll" "$PGO_TOOLS/pgodb140.dll" "$work"
cd "$work"
for edit in 0 1 2; do
    cl /nologo /EHs /O2 /GL /MD /GS- /DEDIT=$edit /c cold.cpp
    if [ $edit = 0 ]; then
        link /nologo /LTCG /GENPROFILE /PGD:cold.pgd /OPT:NOICF cold.obj /OUT:cold.exe
        wine cold.exe 20000
    fi
    link /nologo /LTCG /USEPROFILE /PGD:cold.pgd /Brepro /OPT:NOICF \
        /MAP:cold_$edit.map cold.obj /OUT:cold_$edit.exe
    cp cold_$edit.exe cold_$edit.map "$here"
done
rm -r "$work"
