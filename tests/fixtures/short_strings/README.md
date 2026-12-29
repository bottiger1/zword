# short_strings

`strings.cpp` (with debug information) and `plain.cpp` (without) built by `build.sh` with MSVC
14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime, at `/O1` and
`/O2`. Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `strings_o1.dll` | `b37ffc4c3c36b6e5e6ab6c077ac2a5c1580a94f3976011ce48b845ddd5b6a003` |
| `strings_o2.dll` | `aaf5450cd315841be1dbcab6ca2021c5bacc7ae7a22e85b4f2f812a711fdb9be` |
| `strings_o1.pdb` | `93191fa1dabd5affce4cb90b112b2888be7137a2b17b03bc5a4bb1626efda461` |
| `strings_o2.pdb` | `eb2636bdfc103f255fc3238998f1c9a155feaac0f614a3cad255db6c47bbae04` |

String literals of one character or none given to `char *` parameters or in place of a null
pointer; and what has the address of one without being meant as it: the end of an array or of
another literal, a compared address, numbers, wide characters.
