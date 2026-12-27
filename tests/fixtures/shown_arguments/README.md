# Shown arguments

Calls whose arguments are values joined with an earlier call's result, stack
arguments after many calls that have some, and stack arguments beside an array
with a computed index, and values other work left behind. `shown.cpp` is written for these tests; `build.sh` has
the commands (g++ 13, MSVC 14.50) and builds each image at `O1` and `O2`.

| File | SHA-256 |
| --- | --- |
| `shown-o1.dll` | `17bd141a5790520b71935970f752fb61d54dd1fc0347bdf647e426518ff1da44` |
| `shown-o2.dll` | `7a68d3d353d6ae5f5c1401bee6e20bff38b1df35f125caeac03ac34508db3bf9` |
| `shown-o1.so` | `3324cd00e8fafe294aeb3e036a9e970d26442e665432aa817222d8a6656e47b4` |
| `shown-o2.so` | `fa309de99dd44f0a1f6efb8cb1bf2b19d4cc92cc5e11883ecd102ba1578a9cdd` |
