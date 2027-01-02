# Shown arguments

Calls whose arguments are values joined with an earlier call's result, stack
arguments after many calls that have some, local variables where a stack
argument would lie, and registers a callee only hands on. `shown.cpp` is
written for these tests, `left.cpp` for numbers a function both stores and
passes, and `slots.cpp`, built by MSVC with a PDB, for the
slot above the home space alone: an argument the callee hands on, or a local
array. `build.sh` has the commands (g++ 13, MSVC 14.50) and builds each image
at `O1` and `O2`.

| File | SHA-256 |
| --- | --- |
| `shown-o1.dll` | `04c459b3c287e8019b57cf93e38dcdfc107c834765eea00a19e7ec53c4974d3b` |
| `shown-o2.dll` | `4389928c658bf345b2abed16d934915350c99f8868b19c5ff2e344a5a36062ed` |
| `shown-o1.so` | `1644faec0f33c1ae0c4a3a71b7fb9fffa42993259ea09f24feb718b325cdcb2a` |
| `shown-o2.so` | `8a022cdef2e1b5c06606551b5bc8026d19d210b2940256c2429ac9495a523e0c` |
| `left-o1.dll` | `d400bc35957406ff5bc77a40991bdcdd6e3b73ac493f58a343c1d9802efbccd2` |
| `left-o2.dll` | `32565b006098c922c29c2e990f2d98d349ee076234b7b7903987d75f6333f390` |
| `left-o1.so` | `e427c8f77e09dad73ef33c0dd2b9873d8d9b3565190d94158e297240529c12c0` |
| `left-o2.so` | `3b2b72e08ba9c59de62cc789e3ba0dda46945495dd91015c13056bec3d8ef99f` |
| `slots-o1.dll` | `bc6509725b8589793fc73001f53fea34ceedcd03bb5cd7670d5c6cd51d790597` |
| `slots-o1.pdb` | `4541da205ef32a493ef571b8dba6bb3d765522cacc0d1678d09a9b18b50ff749` |
| `slots-o2.dll` | `98446df3f3c03802aec85e4d51e98bbbcf4447b04e65fa507e779bd6a97ab441` |
| `slots-o2.pdb` | `78b23e0a95c17ddfb3e3148777a7de9d413aa88057a65bfce08d3c55b8019970` |
