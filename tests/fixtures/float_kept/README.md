# float_kept

Used by `tests/float_kept.rs`: floating-point values (and one in EAX) a caller
keeps over a call in registers its convention does not preserve, because the
compiler knows that the callee leaves them alone. Self-written source; rebuild
with `build.sh`.
