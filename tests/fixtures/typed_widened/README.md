# typed_widened

`widened.cpp` built by `build.sh`: `widened_o1.dll` (`/O1`) and `widened_o2.dll` (`/O2`) with their PDBs
by MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime, and
`widened.so` by g++ 13.3.0 (`-Os`) with its DWARF. Synthetic names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `widened_o1.dll` | `cfc3b74cb8dc12c018b09046d391251af7c8a9c093da6b6236e7b96f5a8ba858` |
| `widened_o1.pdb` | `303ebfd13a0318c19fd02e0bec7c10fb447a4fc1ec134a028359070828a807f5` |
| `widened_o2.dll` | `75b237d309fbe076c508d745b2a75f0a991128b7ea294464aba5e7adecffa80d` |
| `widened_o2.pdb` | `9745c194eb9a69bac84bd81b3b0d24cf732d6357179bc733384e2f7628290d32` |
| `widened.so` | `66dc8e84410e6ecf2fc5e13f0a96cf15a1ada54e843ac2a2e70bd43d288c2ef9` |

`int` parameters the code widens to 64 bits without their sign, and two of `bool` one of which goes on
to a function that sets the low byte of its register for the next. Read by the tests
`a_widened_parameter_keeps_its_zero_extension` and `a_byte_handed_on_leaves_the_prototype`.
