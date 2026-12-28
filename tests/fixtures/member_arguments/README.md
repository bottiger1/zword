# member_arguments

`calls.cpp` built by `build.sh` as `calls.dll` with `calls.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and as `calls.so` by
g++ 13.3.0 (`-O2 -g`). Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `calls.dll` | `42cfcc311f7c58d167d998a36fc3429c2536ec33d08ee7f8a7b6ff547b592661` |
| `calls.pdb` | `b8fc22e09cb3e12c3bfd55cb27ef8b62df969c6894292e60fd1c7ceed223e777` |
| `calls.so` | `1271b6716e083099273a49676c3d9e3702f64b96b89771a6dd0f6eafe13234f7` |

Addresses of members that start where another does, given to pointer parameters, two of them after
a `float` and after a structure passed by value, and one of a member of a base class.
