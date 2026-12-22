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
