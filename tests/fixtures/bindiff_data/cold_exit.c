/* cold_exit.c: functions that keep no frame and whose rare path gcc moves
   to a .cold part that returns by itself, never jumping back; built as a
   position-dependent executable. EDIT changes ce_one's part, and
   ce_leaf, a function that ce_tail tail-calls. */
__attribute__((cold, noinline)) void ce_sink(int v);
__attribute__((noinline)) void ce_sink(int v) { __asm__ volatile("" : : "r"(v)); }

#ifndef EDIT
#define K_ONE 3
#else
#define K_ONE 7
#endif
#define K_TWO 5

#define F(NAME, K)                               \
    int NAME(const int *p, int n)                \
    {                                            \
        if (__builtin_expect(n < 0, 0)) {        \
            ce_sink(n * K);                      \
            ce_sink(K + 100);                    \
            return -1;                           \
        }                                        \
        return p[n & 7] + 1;                     \
    }

F(ce_one, K_ONE)
F(ce_two, K_TWO)

/* A tail call: ce_leaf is a function of its own, not code of ce_tail. */
__attribute__((noipa)) int ce_leaf(int v) { return v * K_ONE; }
__attribute__((noipa)) int ce_tail(int v) { return ce_leaf(v + 1); }
