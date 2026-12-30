# pad_values

`pads.so` is built by `build.sh` from `pads.cpp` with g++ 13.3.0 (`-O2`,
no standard library, stripped). Its imports are not defined.

| Function | What it has |
|---|---|
| `sometimes` | a value read as 64 bits only under an `if`, and a call behind the `if` whose exceptions reach a cleanup that reads its register |
| `always` | the same value read as 64 bits in front of every call that reaches the cleanup |
| `kept` | a value the cleanup reads, which the text gives a variable of its own behind the calls that throw |
