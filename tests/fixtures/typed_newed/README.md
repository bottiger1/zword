# typed_newed

`build.sh` builds `newed.cpp`: `newed-o1`, `newed-o2` (`.dll` with `.pdb`) by MSVC 14.50 (cl.exe, x64, `/O1`
and `/O2`) under Wine with msvc-wine, and `newed-o1.so`, `newed-o2.so`, `newed-os.so` by g++ 13 (`-O1`, `-O2`,
`-Os`, DWARF), without the C runtime. Synthetic names only; the images are never run. SHA-256:

| File | SHA-256 |
|---|---|
| `newed-o1.dll` | `8cd949a994ab88896d0a8a456e2109bfee1cfd70408d7060095f959447dcfb75` |
| `newed-o1.pdb` | `9e6cf3b73318efd77df4567bd49403398adfcaaa3c8cc14277a499c952464755` |
| `newed-o1.so` | `559b1becad282e368c5bc12c7369f097a3a5e9daa970c6be7774a73e0ed84f1a` |
| `newed-o2.dll` | `d917223861d6bbc87ac2dc5f2806f00e7ac3bc397a680beb521b66c1474e8131` |
| `newed-o2.pdb` | `16164c3d64f6a3aaa370596dc1a3f259742f6f6269374e884efe35c5747b0c05` |
| `newed-o2.so` | `d8ffe442e1150e20457041ebf4795dac87b2af58b55085cde3c302758682ac2a` |
| `newed-os.so` | `8c6333575c02f8f12562c9dd44b52a98f41cbc2d83695aa847b18fdc8a283d25` |

Memory from `operator new` with a constructor called on it or compiled in; and memory the constructor does not
say everything of: a derived class whose own members are behind those of the base, a block with the count of
the elements before them, two classes on two paths, and memory read as numbers before. Read by the tests
`new_memory_*` of `tests/called_types.rs`.
