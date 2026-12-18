/* cold_exit.c: functions that keep no frame and whose rare path gcc moves
   to a .cold part that returns by itself, never jumping back; built as a
   position-dependent executable. EDIT changes only ce_one's part. */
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
