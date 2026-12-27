# Shown arguments

Calls whose arguments are values joined with an earlier call's result, stack
arguments after many calls that have some, local variables where a stack
argument would lie, and registers a callee only hands on. `shown.cpp` is written for these tests; `build.sh` has
the commands (g++ 13, MSVC 14.50) and builds each image at `O1` and `O2`.

| File | SHA-256 |
| --- | --- |
| `shown-o1.dll` | `04c459b3c287e8019b57cf93e38dcdfc107c834765eea00a19e7ec53c4974d3b` |
| `shown-o2.dll` | `4389928c658bf345b2abed16d934915350c99f8868b19c5ff2e344a5a36062ed` |
| `shown-o1.so` | `1644faec0f33c1ae0c4a3a71b7fb9fffa42993259ea09f24feb718b325cdcb2a` |
| `shown-o2.so` | `8a022cdef2e1b5c06606551b5bc8026d19d210b2940256c2429ac9495a523e0c` |
