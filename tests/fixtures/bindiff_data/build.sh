#!/bin/sh
# Build the base program and every one-edit variant of places.c at -O0 and
# -O2 as freestanding position-independent x86-64 ELF executables with
# symbols. Needs zig (0.13 or later) on PATH. Run from this directory.
set -e
for o in O0 O2; do
  zig cc -target x86_64-linux-none -$o -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
    -Wl,--build-id=none -o places_${o}_base.elf places.c
  for e in glob order store elem member table pointers cases winit wtbl wswap big bigl wstr wstrr ptabw maj ucall utab; do
    zig cc -target x86_64-linux-none -$o -fno-inline -fPIE -pie -nostdlib -ffreestanding -g0 -fno-sanitize=all \
      -Wl,--build-id=none -DEDIT_$e -o places_${o}_$e.elf places.c
  done
done
