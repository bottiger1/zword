# float_slots

Numbers in 16-byte slots of the frame, and numbers read through pointers an
image keeps, for `tests/onecall.rs`. Built by `build.sh` from `slots.c`; no
runtime libraries, no debug information. No image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `slots.dll` | MSVC 19.50 `/O2` | `660de816cc1706940e93616e442885a59b3ebe84904a149f9d738580ed2cc0c4` |
| `slots.so` | gcc 13 `-O2` | `435d0d6ed27a76183457af210ee52f04b61ac3edccaf0e6341f6fcd293a0c488` |

| Function | What it reads |
|---|---|
| `spilled` | two lanes of a register stored whole before a call |
| `whole` | the same, and the register as one |
| `counted` | an integer lane: twice as an integer, once as a number |
| `scaled` | two numbers through a global |
| `both` | two numbers and an integer |
| `given` | numbers, and the pointer as an integer |
| `fewer` | a number and two integers |
| `moved` | two numbers, and the pointer is written |
| `unaligned` | two numbers at offsets 6 and 9 |

GCC loads the global again after each call; MSVC, which sees that the callee
leaves it alone, keeps it in a register.
