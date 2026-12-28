# member_arguments

`calls.cpp` built by `build.sh` as `calls.dll` with `calls.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and as `calls.so` by
g++ 13.3.0 (`-O2 -g`). Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `calls.dll` | `2a2c87ac5989d9e53731fe4f454755b2e2dd5ce5932f6e7b21a2df15a95b0013` |
| `calls.pdb` | `9f31eb79323f72bd6130b6bec7244021f425a678056537517e4f700d7c338b80` |
| `calls.so` | `c08a0a14520fb97ed3a35e5326a0a298bfe434cfcd3964c12b5e15004feffcca` |

Addresses of members that start where another does, given to pointer parameters, two of them after
a `float` and after a structure passed by value.
