/* A read-only table longer than the bytes a set records of a place. */
static const unsigned table[24] = {
    101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
    117, 118, 119, 120, 121, 122, 123, 124,
};
__attribute__((noinline)) unsigned lib_lookup(unsigned i) { return table[i % 24] * 3 + i; }
