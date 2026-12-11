#!/bin/sh
# Builds proofs.so (x86-64 ELF: g++ 11.4, hidden visibility, stripped, gold
# with --icf=all), proofs-symbols.so (the same, with its symbol table),
# proofs-tables.so (the same, with only its vtable symbols) and
# proofs.dll (x86-64 PE: MSVC cl 14.50 under Wine, /OPT:ICF) from
# proofs.cpp, and table_after.dll and table_after.exe (/FIXED, no
# relocations) from table_after.cpp the same way, and table_mid.so and
# table_mid.dll from table_mid.cpp. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
CL_EXE="${CL_EXE:-cl}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for symbols in stripped symbols; do
    name=proofs
    strip=-s
    if [ "$symbols" = symbols ]; then
        name=proofs-symbols
        strip=
    fi
    # From the source's directory: the symbol table names the file as given.
    (cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden $strip -ffunction-sections \
        -fno-exceptions -fno-devirtualize-speculatively \
        -fuse-ld=gold -Wl,--icf=all -Wl,-soname,$name.so \
        -o "$out/$name.so" proofs.cpp)
done
# Only the vtable symbols: their sizes give the tables' extent.
objcopy --strip-all --keep-symbol=_ZTV3Box --keep-symbol=_ZTV5Named --keep-symbol=_ZTV5Shape \
    --keep-symbol=_ZTV6Square "$out/proofs-symbols.so" "$out/proofs-tables.so"
(cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden -s -ffunction-sections -fdata-sections \
    -fno-exceptions -fno-devirtualize-speculatively -fuse-ld=gold -Wl,--icf=all \
    -Wl,-soname,table_mid.so -o "$out/table_mid.so" table_mid.cpp)
cd "$tmp"
cp "$here/proofs.cpp" .
cp "$here/table_after.cpp" "$here/table_mid.cpp" .
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /LD proofs.cpp /link /OPT:REF /OPT:ICF
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /LD table_after.cpp \
    /link /OPT:REF /OPT:ICF
# The same as an executable without relocations.
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /DEXE /Fetable_after.exe table_after.cpp \
    /link /OPT:REF /OPT:ICF /FIXED
WINEDEBUG=-all "$CL_EXE" /nologo /O2 /GS- /Gy /GR /MD /LD table_mid.cpp /link /OPT:REF /OPT:ICF
cp proofs.dll table_after.dll table_after.exe table_mid.dll "$out/"
