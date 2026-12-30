# typed_one_class

`classes.cpp` built by `build.sh`: `classes.dll` with `classes.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `classes.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `classes.dll` | `8a7165fa4f6f33f3cbb7ebb6169b4cac0672fda7e3a618fc9e121a3b0dccaeb8` |
| `classes.pdb` | `ae99c44e4e53cf98ea0a9536f0b38508598cba032fbf606fc00d6a0accd3e1ce` |
| `classes.so` | `0104d0f933cd0360d4af878bc61954a73d5ba7086b419547b4ad196f6cb0e5df` |

Functions that convert a pointer to a class again and again, twice, and to another class on each
way. Read by `tests/typed_one_class.rs`.
