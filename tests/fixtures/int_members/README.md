# int_members

`members.cpp` built by `build.sh`: `members.dll` with `members.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, `members.so` with its DWARF by g++ 13
(`-O2`), both without a C runtime. Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `members.dll` | `46a2ea1fc9348f64e0936dea324dbd9156765065840406232bc9f6ee0a4cb33e` |
| `members.pdb` | `4832fe86c8359320252369e424a7d310d87c53e47443cd90cf8470faf650e82e` |
| `members.so` | `e9c5a0506bdea8cc2169535c39b83ed0fde3d7cf219834de5257b690cc8cce8b` |

Members of 32 bits (`int`, `unsigned`, enumerations, `volatile`) that are converted to `float` or
given to variables, and products, shifts and negations of what an `int *` leads to, which wrap.
