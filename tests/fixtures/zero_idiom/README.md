# zero_idiom

Synthetic names only, nothing from the reference images.

Built by `build.sh`:

- `zero.dll` (sha256 `20a08c1269f9ee1671637d8b980bef91db50b7c51c69bda6043db8196f2964f4`):
  `zero.s` assembled and linked by zig 0.17.1 (`zig cc -target x86_64-windows-gnu -shared`).
  `fill` zeroes R10D with `xor r10d, r10d` on six paths none of which dominates another and
  stores it; a seventh path stores `al ^ ah`.
