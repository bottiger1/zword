# Shown arguments

Calls whose arguments are values joined with an earlier call's result, stack
arguments after many calls that have some, and stack arguments beside an array
with a computed index. `shown.cpp` is written for these tests; `build.sh` has
the commands (g++ 13, MSVC 14.50) and builds each image at `O1` and `O2`.

| File | SHA-256 |
| --- | --- |
| `shown-o1.dll` | `1682e4b50ca08fc056b854cf044cc7ff9781f42641183459eba305412af7d871` |
| `shown-o2.dll` | `1d0fc40abc108fc29aaa7083e955d8ea38f491ff0513d534b7c9cae926c5e680` |
| `shown-o1.so` | `278c5e91f9a9cb9a342380263c38afa4f001c019fb49cebc3d61bc402c92c243` |
| `shown-o2.so` | `2e048890f9b1a0989f616b6d505c2ec79f5db9220f01b32430dd100470bdb34d` |
