/* Reads the table hidden.c defines (see there). */
#define N __attribute__((noinline))
extern int (*hidden_ops[2])(int);
N int t_hidden(int i, int x) { return hidden_ops[i & 1](x); }
