# symbol_units

`units.so`, built from `units.cpp` by `build.sh` with g++ 13.3.0 (`-O2`): a symbol table and no debug
information, so the mangled names alone state the parameters' types. Synthetic names only; it is never
run. SHA-256: `62e7c725b7175d36ecd2895f1d5472196d84aab59a30e68c1f83d30510c72aba`.

Read by the test `the_type_of_a_symbol_fixes_the_unit_of_the_body` (`tests/classes.rs`).
