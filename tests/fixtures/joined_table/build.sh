#!/bin/sh
# copy.dll: copy.asm built by ml64.exe and link.exe of MSVC 14.50 under Wine
# with msvc-wine, without the C runtime.
set -eu
cd "$(dirname "$0")"
ml64 /nologo /c /Brepro copy.asm
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
    /EXPORT:copy_blocks /EXPORT:copy_loose /EXPORT:framed /OUT:copy.dll copy.obj
rm -f copy.obj copy.lib copy.exp
