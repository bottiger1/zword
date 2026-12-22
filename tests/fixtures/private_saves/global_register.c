/* The program's own stores of a register's value in arrays an index reads,
   with the register put back from there: global register variables. No
   save of the compiler's, and the unwind table names none. Built by build.sh
   with GCC. Never run. */
register long current asm("rbx");
register long other asm("r15");
extern long probe(const void *);

long entered(long i, long x, long y, long j) {
    long a[4];
    a[0] = x;
    a[1] = current;
    a[2] = y;
    a[3] = x + y;
    current = x;
    long r = a[i];
    a[j] = y;
    r += a[i];
    current = a[1];
    return r;
}
/* Beside the saves of the compiler's own registers. */
struct record {
    long tag, kept, result;
};
long history(long n, long x) {
    struct record f[3];
    long s = 0;
    f[0].tag = x;
    f[0].kept = other;
    f[0].result = 0;
    f[1].tag = n;
    f[1].kept = x;
    f[1].result = 1;
    f[2] = f[1];
    other = probe((void *)x);
    for (long i = 0; i < n; i++) s = s * 3 + f[i].kept;
    other = f[0].kept;
    return s;
}
/* The entry value of RBP kept in an array while the compiler's own code
   saves RBP in another slot. */
long both(const void *o, long i, long n) {
    long a[4];
    asm volatile("movq %%rbp, 8(%0)" : : "r"(a) : "memory");
    long sum = 0;
    for (long k = 0; k < n; k++) sum += probe(o) * a[i];
    return sum + a[n];
}
