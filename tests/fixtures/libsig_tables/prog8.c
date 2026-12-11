/* The same dispatcher over a table of other functions. */
int lib_dispatch(int i, int x);
__attribute__((noinline)) int ua(int x) { return x * 1000; }
__attribute__((noinline)) int ub(int x) { return x - 99999; }
struct row { int id; int (*fn)(int); };
static const struct row my_table[2] = {{11, ua}, {22, ub}};
__attribute__((noinline)) int my_dispatch(int i, int x) {
    const struct row *r = &my_table[i & 1];
    return r->fn(x) * r->id + my_table[(i + 1) & 1].id;
}
int main(int argc, char **argv) { (void)argv; return my_dispatch(argc, 3) + (COPYONLY ? 0 : lib_dispatch(argc, 4)); }
