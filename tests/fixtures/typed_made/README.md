# typed_made

`made.cpp` built by `build.sh`: `made.dll` with `made.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`) under
Wine with msvc-wine, without the C runtime, and `made.so` by g++ 13 (`-O2`, DWARF). Synthetic names
only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `made.dll` | `73e2033cff4c6858b0a6f328c4e4971adca43ef4f8918debf820a4ac6a189c8d` |
| `made.pdb` | `7e01a3bef72e645804cfa25b2159b971a3489bdc1e95cd36470e7b351202d4d0` |
| `made.so` | `6b40f2d17e9e6f952db955d95b30306fdb235556eace27a3e6d53cba559697d8` |

Objects made by a constructor or a table store in memory that was read as something else before, and
memory taken as an object that was there. Read by the test
`what_is_read_before_an_object_is_made_is_not_of_it`.
