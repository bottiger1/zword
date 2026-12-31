# pad_calls

`calls.so` is built by `build.sh` from `calls.cpp` with g++ 13.3.0 (`-O2`,
no standard library, stripped). Its imports are not defined. The
first three functions make the call `may(b)` in two arms:

| Function | What an exception of the two calls runs |
|---|---|
| `two_cleanups` | `drop(1)`, and `drop(2)` |
| `one_cleanup` | `drop(1)`, and nothing |
| `same_cleanup` | `drop(1)` either way |

The others call `twice(int)` in one arm and `twice(unsigned)` in the other,
both of which print as `twice(rsi)`: `overloads` with no cleanup,
`overloads_in_guard` with one cleanup for both calls.
