# pad_slots

`slots.so` is built by `build.sh` from `slots.cpp` with g++ 13.3.0 (`-O1`,
no standard library, stripped), and `named.so` from the same source with `-g`
and not stripped. `alloca.so` is built from `alloca.cpp` (`-O2`, stripped).
Their imports are not defined.

| Function | What it has |
|---|---|
| `handed` | a variable in the frame that a catch handler sets and the body returns |
| `own` | one that only the handler uses |
| `again` | one that the handler sets and the body sets again before it reads it |
| `read` | one that the body sets and only the handler reads |
| `nested` | one that the handler of an inner try sets, and the handler of the outer one reads when a call between the two throws |
| `logs` (`alloca.so`) | one that the body alone sets, in a function that calls `alloca` and whose handler pushes two stack arguments |
