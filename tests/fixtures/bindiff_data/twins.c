/* Twins: ma and mb have the same instructions and read nothing, so
   without names nothing tells them apart and neither is paired. t_twin
   calls one of them through a table. EDIT_move puts a function before
   them, so every address moves while the code stays the same. EDIT_differ
   does the same and has mb add another number: then which one t_twin
   reaches matters. */
#define KEEP __attribute__((noinline, used))

#if defined(EDIT_move) || defined(EDIT_differ)
KEEP int u_pad(int x) {
    int s = 0;
    for (int i = 0; i < x; i++)
        s += i * x;
    return s;
}
#endif

KEEP int ma(int x) { return x * 7 + 1; }
#ifdef EDIT_differ
KEEP int mb(int x) { return x * 7 + 2; }
#else
KEEP int mb(int x) { return x * 7 + 1; }
#endif

static int (*const tab[2])(int) = {ma, mb};
KEEP int t_twin(int i) { return tab[i & 1](i); }
KEEP int t_other(int i) { return i * 3 + 5; }

void _start(void) {
    t_twin(1);
    t_other(2);
#if defined(EDIT_move) || defined(EDIT_differ)
    u_pad(3);
#endif
    for (;;) {
    }
}
