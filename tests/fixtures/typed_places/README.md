# typed_places

`slots.cpp` (`/O1`) and `numbers.cpp` (`/O2`) built by `build.sh` with MSVC 14.50 (cl.exe
19.50.35741, x64) under Wine with msvc-wine, without the C runtime, into `places.dll` with
`places.pdb`. Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `places.dll` | `9dea2ad14ae65067d98850b2ad8b4c4a2332511db4f35dd21afa657c529730ae` |
| `places.pdb` | `df8b48d354714a0284ced51a4388a59b48c4e352aaed26430b143e578d3367c4` |

A local array where a call with more arguments would have its fifth, read by an index; `float`
arguments whose callee does not read them; a `float` that follows a join, without its sign, as an
`int`.
