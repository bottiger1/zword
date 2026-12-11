/* A table the library keeps hidden, defined here and read in hidden_use.c,
 * which sees an ordinary declaration: assembled without relaxable GOT
 * relocations, the read goes through a GOT slot the loader fills with the
 * table's own address. EDIT_ops swaps the two entries. */
#define N __attribute__((noinline))
#define H __attribute__((visibility("hidden")))
N int op_a(int x) { return x + 1; }
N int op_b(int x) { return x * 3; }
#ifdef EDIT_ops
H int (*hidden_ops[2])(int) = {op_b, op_a};
#else
H int (*hidden_ops[2])(int) = {op_a, op_b};
#endif
