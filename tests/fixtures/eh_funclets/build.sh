#!/bin/sh
# funclets_fh4.dll and funclets_fh3.dll: funclets.cpp built by MSVC 14.50
# (cl.exe 19.50, x64) under Wine with msvc-wine, with the FH4 tables (the
# default) and the FH3 tables (`/d2FH4-`), no PDB. Each linker map
# (`.map`) lists the funclets MSVC emitted. Run with MSVC's bin/x64 on PATH
# and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for tables in fh4 fh3; do
    flag=
    [ "$tables" = fh3 ] && flag=/d2FH4-
    cl /nologo /O2 /EHs /MD /LD /GS- $flag /Brepro funclets.cpp \
        /Fe:funclets_$tables.dll /link /Brepro /MAP:funclets_$tables.map
    rm -f funclets.obj funclets_$tables.lib funclets_$tables.exp
done
