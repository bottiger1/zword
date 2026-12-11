#!/bin/sh
# Compile shapes.cpp into shapes.so (x86-64 ELF) and shapes.dll (x86-64 PE)
# with their RTTI. Needs zig (checked with 0.17.1). The three C++ runtime
# vtables the RTTI points to are left undefined on ELF and imported from an
# import library on PE, as a program linked against the runtime has them.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
flags="-O2 -fvisibility=hidden -fno-exceptions -fno-threadsafe-statics -nostdlib -nostdlib++ -s"
zig c++ -target x86_64-linux-gnu $flags -shared -fPIC -o "$out/shapes.so" "$here/shapes.cpp"
# The same code with only its vtable symbols, whose sizes give the tables'
# extent.
zig c++ -target x86_64-linux-gnu $(echo "$flags" | sed 's/ -s$//') -shared -fPIC \
    -o "$scratch/shapes.so" "$here/shapes.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$scratch/shapes.so" "$out/shapes-tables.so"
cat > "$scratch/rtti.def" <<'DEF'
LIBRARY rtti.dll
EXPORTS
    _ZTVN10__cxxabiv117__class_type_infoE DATA
    _ZTVN10__cxxabiv120__si_class_type_infoE DATA
    _ZTVN10__cxxabiv121__vmi_class_type_infoE DATA
DEF
zig dlltool -m i386:x86-64 -d "$scratch/rtti.def" -l "$scratch/rtti.a"
zig c++ -target x86_64-windows-gnu $flags -shared -Wl,--entry=entry \
    -o "$out/shapes.dll" "$here/shapes.cpp" "$scratch/rtti.a"
rm -f "$out/shapes.lib" "$out/shapes.pdb"
