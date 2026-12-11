/* The same code over tables of other functions; library not called. */
__declspec(noinline) int ua(int x) { return x * 1000; }
__declspec(noinline) int ub(int x) { return x - 99999; }
struct row { int id; int (*fn)(int); };
static const struct row my_table[2] = {{11, ua}, {22, ub}};
static int (*const my_ops[2])(int) = {ua, ub};
__declspec(noinline) int my_dispatch(int i, int x) {
    const struct row *r = &my_table[i & 1];
    return r->fn(x) * r->id + my_table[(i + 1) & 1].id;
}
__declspec(noinline) int my_apply(int i, int x) { return my_ops[i & 1](x) * 5 + my_ops[(i + 1) & 1](x + 1); }
int main(int argc, char **argv) { (void)argv; return my_dispatch(argc, 3) + my_apply(argc, 4); }
