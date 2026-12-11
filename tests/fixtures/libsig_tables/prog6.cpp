// B has A's layout and constructor code, but other virtuals.
inline void *operator new(unsigned long, void *p) noexcept { return p; }
struct A { virtual int f(int x); virtual int g(int x); int k, m, n; };
A *initA(void *p, int k);
int useA(A *a, int x);
struct B {
    virtual int f(int x);
    virtual int g(int x);
    int k, m, n;
    B(int k0) : k(k0 * 7 + 3), m(k0 ^ 0x55), n(k0 - 11) {}
};
__attribute__((noinline)) int B::f(int x) { return x * 100 - k; }
__attribute__((noinline)) int B::g(int x) { return x + k * 1000; }
__attribute__((noinline)) B *initB(void *p, int k) { B *b = new (p) B(k); b->n += b->m * 9; return b; }
static long bufa[8], bufb[8];
int main(int argc, char **) {
    A *a = initA(bufa, argc);
    B *b = initB(bufb, argc);
    return useA(a, 2) + ((A *)b)->f(2);
}
