// B is a copy of A under another name (same virtual
// bodies); only its RTTI (complete object locator, type descriptor) differs.
#include <typeinfo>
struct A { virtual int f(int x); virtual int g(int x); int k, m, n; A(int); };
A *initA(void *p, int k);
int useA(A *a, int x);
struct B {
    virtual int f(int x);
    virtual int g(int x);
    int k, m, n;
    B(int k0) : k(k0 * 7 + 3), m(k0 ^ 0x55), n(k0 - 11) {}
};
__declspec(noinline) int B::f(int x) { return x * 3 + k - m * n + (x >> 3) * k; }
__declspec(noinline) int B::g(int x) { return (x ^ k) + (m << 2) - n * (x | 5); }
__declspec(noinline) B *initB(void *p, int k) { B *b = new (p) B(k); b->n += b->m * 9; return b; }
static long long bufa[8], bufb[8];
int main(int argc, char **) {
    B *b = initB(bufb, argc);
    int r = b->f(2) + (int)typeid(*b).name()[6];
#if COPY
    r += useA(initA(bufa, argc), 2);
#endif
    return r;
}
