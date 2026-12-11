// A class whose vtable a library function stores.
inline void *operator new(unsigned long, void *p) noexcept { return p; }
struct A {
    virtual int f(int x);
    virtual int g(int x);
    int k, m, n;
    A(int k0) : k(k0 * 7 + 3), m(k0 ^ 0x55), n(k0 - 11) {}
};
__attribute__((noinline)) int A::f(int x) { return x * 3 + k - m * n; }
__attribute__((noinline)) int A::g(int x) { return (x ^ k) + (m << 2) - n; }
__attribute__((noinline)) A *initA(void *p, int k) { A *a = new (p) A(k); a->n += a->m * 9; return a; }
__attribute__((noinline)) int useA(A *a, int x) { return a->f(x) * 5 + a->g(x + 1); }
