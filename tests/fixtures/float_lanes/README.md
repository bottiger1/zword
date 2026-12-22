# float_lanes

Vectors of three and four floats that compilers keep in one XMM register,
and packed code that is no such vector, for `tests/onecall.rs`. Built by
`build.sh` from `lanes.c`, `joins.c` and `guarded.cpp`; no runtime libraries, no debug information.
No image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `lanes.dll` | MSVC 19.50 `/O2` | `186dec248c337bb7e6753ff716672fea44b5246cd2e03a6fb386fa59e6e06efd` |
| `lanes.so` | gcc 13 `-O2` | `539b50bf3fde2f7c0e4a497fd3a7fcaef670ce00c625dd2c14635a64271b32f5` |
| `joins.dll` | MSVC 19.50 `/O1` | `30cf9bee26a734fb5aedd49f7c7d73c314e04bbdce8de1dea370e47784c00f81` |
| `joins.so` | gcc 13 `-Os` | `07752c1fd674d7d5d28ca4e1a1a3ac98a75610ed9557e6dab1b801c4914b1823` |
| `guarded.so` | g++ 13 `-O2` | `5b09331e8b9e9a60f2720703312a6c44b05c9251d221d144db7615288a76a0bd` |

| Function | Code |
|---|---|
| `dot3` | three lanes of a product added; the register is the result, so its upper lanes stay visible |
| `along` | the lanes of `a + b * t` stored one by one |
| `mirror` | sign and absolute masks over a load, stored by lanes |
| `larger` | a choice by a compare mask, which MSVC makes MAXPS |
| `widen` | CVTPS2PD of two floats |
| `retag` | an integer in the fourth lane beside a float in the first |
| `fields` | a mask over integers: no float |
| `blend`, `fill` | whole vectors, once and in a loop, with constants |
| `both` | a lane read of a register that is returned whole |
| `order` | lanes loaded before a store that may change them |
| `halves` | a call of a function of the image that returns a float |
| `whole_pair`, `low_pair` | two callers of one function, one of which reads its register whole |
| `through` | a call through a pointer |

In `joins.c` a value feeds a join, which is stored, and is read again after
it, in an XMM register:

| Function | Read again as |
|---|---|
| `argument` | the argument of a call |
| `constant_result`, `loaded_result` | the result |
| `argument_double` | the argument of a call, a double |
| `before_last` | the result, from the last step but one of a loop |

In `guarded.cpp` a call in a `try` block takes a dot product, and registers
hold what only the handler reads, which the function's body has no use for:

| Function | Code |
|---|---|
| `guarded` | only lanes of the product are read |
| `kept` | the product is also stored whole after the call |
