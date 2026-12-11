/* A read-only table of {id, function} rows. */
__attribute__((noinline)) int fa(int x) { return x * 3 + 1; }
__attribute__((noinline)) int fb(int x) { return (x ^ 0x5a) - 7; }
struct row { int id; int (*fn)(int); };
static const struct row table[2] = {{11, fa}, {22, fb}};
__attribute__((noinline)) int lib_dispatch(int i, int x) {
    const struct row *r = &table[i & 1];
    return r->fn(x) * r->id + table[(i + 1) & 1].id;
}
