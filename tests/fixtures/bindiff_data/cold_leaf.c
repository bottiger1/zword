/* cold_leaf.c: functions that keep no frame and whose rare path gcc moves
   to a .cold part, which then has an unwind row like a function's own;
   EDIT changes only cl_one's part. */
__attribute__((cold, noinline)) void cl_sink(int v);
__attribute__((noinline)) void cl_sink(int v) { __asm__ volatile("" : : "r"(v)); }

#ifndef EDIT
#define K_ONE 3
#else
#define K_ONE 7
#endif
#define K_TWO 5

#define F(NAME, K)                                \
    int NAME(const int *p, int n)                 \
    {                                             \
        int s = 0;                                \
        for (int i = 0; i < n; i++) {             \
            if (__builtin_expect(p[i] < 0, 0)) {  \
                cl_sink(p[i] * K);                \
                cl_sink(K + 100);                 \
                return -1;                        \
            }                                     \
            s += p[i];                            \
        }                                         \
        return s;                                 \
    }

F(cl_one, K_ONE)
F(cl_two, K_TWO)
