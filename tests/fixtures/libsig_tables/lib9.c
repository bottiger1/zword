/* A table of {id, function} rows and a table of functions only. */
__declspec(noinline) int fa(int x) { return x * 3 + 1; }
__declspec(noinline) int fb(int x) { return (x ^ 0x5a) - 7; }
struct row { int id; int (*fn)(int); };
static const struct row table[2] = {{11, fa}, {22, fb}};
static int (*const ops[2])(int) = {fa, fb};
__declspec(noinline) int lib_dispatch(int i, int x) {
    const struct row *r = &table[i & 1];
    return r->fn(x) * r->id + table[(i + 1) & 1].id;
}
__declspec(noinline) int lib_apply(int i, int x) { return ops[i & 1](x) * 5 + ops[(i + 1) & 1](x + 1); }
