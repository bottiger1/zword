#!/bin/sh
# Compile members.cpp into members.so (x86-64 ELF) and members.dll (x86-64
# PE) with their RTTI and exported symbols. Needs zig (checked with
# 0.17.1). The three C++ runtime vtables the RTTI points to are left
# undefined on ELF and imported from an import library on PE.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
flags="-O2 -fno-exceptions -fno-threadsafe-statics -nostdlib -nostdlib++ -s"
zig c++ -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/members.so" "$here/members.cpp"
cat > "$scratch/rtti.def" <<'DEF'
LIBRARY rtti.dll
EXPORTS
    _ZTVN10__cxxabiv117__class_type_infoE DATA
    _ZTVN10__cxxabiv120__si_class_type_infoE DATA
    _ZTVN10__cxxabiv121__vmi_class_type_infoE DATA
DEF
zig dlltool -m i386:x86-64 -d "$scratch/rtti.def" -l "$scratch/rtti.a"
zig c++ -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry \
    -o "$out/members.dll" "$here/members.cpp" "$scratch/rtti.a"
rm -f "$out/members.lib" "$out/members.pdb"
