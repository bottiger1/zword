/* lib_apply's code over a table whose first function is
   the other object's helper (code copy), not lib16a's. */
static __declspec(noinline) int u1(int x) { return x * 1000 - 99999 + (x >> 4) * 3; }
static __declspec(noinline) int u2(int x) { return (x * 11) - (x >> 3) + 0x777; }
static int (*const my_ops[2])(int) = {u1, u2};
__declspec(noinline) int my_apply(int i, int x) { return my_ops[i & 1](x) * 5 + my_ops[(i + 1) & 1](x + 1); }
int lib_b(int x);
int main(int argc, char **argv) { (void)argv; return my_apply(argc, 3) + (COPY ? lib_b(argc) : 0); }
