# result_kept

Used by `tests/result_kept.rs`: integer results that a function makes before
its last call and leaves in RAX over it, since the compiler knows that the
callee leaves RAX alone (GCC's `-fipa-ra`, MSVC's `/GL`). MSVC ends such a
function in a jump to the callee; GCC writes `call; ret`, and a jump only
where the function returns nothing or what the callee returns.

- `kept.dll`: MSVC 14.50, `/O2 /GL`
- `small.dll`: MSVC 14.50, `/O1 /GL`
- `kept.so`: GCC 13, `-O2`, stripped

`build.sh` rebuilds them.
