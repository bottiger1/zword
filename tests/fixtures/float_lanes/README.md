# float_lanes

Vectors of three and four floats that compilers keep in one XMM register,
and packed code that is no such vector, for `tests/onecall.rs`. Built by
`build.sh` from `lanes.c`; no runtime libraries, no debug information.
Neither image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `lanes.dll` | MSVC 19.50 `/O2` | `186dec248c337bb7e6753ff716672fea44b5246cd2e03a6fb386fa59e6e06efd` |
| `lanes.so` | gcc 13 `-O2` | `539b50bf3fde2f7c0e4a497fd3a7fcaef670ce00c625dd2c14635a64271b32f5` |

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
