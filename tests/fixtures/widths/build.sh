#!/bin/sh
# Compile widths.c into widths.so (gcc 13) and widths.dll (MSVC; `cl` and
# its x64 libraries on the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
gcc-13 -O2 -w -fno-builtin -fcf-protection=none -fno-asynchronous-unwind-tables \
    -shared -fPIC -nostdlib -Wl,--build-id=none -Wl,-z,noseparate-code \
    -o "$out/widths.so" "$here/widths.c" -lc
strip --strip-unneeded "$out/widths.so"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cp "$here/widths.c" "$scratch/"
(cd "$scratch" && cl /nologo /O2 /GS- /MD /LD widths.c /Fe:widths.dll \
    /link /NODEFAULTLIB /ENTRY:entry ucrt.lib vcruntime.lib /BREPRO)
cp "$scratch/widths.dll" "$out/widths.dll"
