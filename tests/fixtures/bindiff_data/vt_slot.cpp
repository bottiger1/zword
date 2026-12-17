/* Builds of a DLL (MSVC x64) whose virtual function Shape::f reads a
 * read-only table by index, whose extent no symbol gives: it is the same
 * code at best. Ring::f has the same code over another table, so neither
 * pairs by its exact code; they pair by their callers, vt_direct and
 * vt_ring. vt_make stores Shape's virtual table, in whose first slot
 * Shape::f lies.
 *   EDIT_base:  the base build.
 *   EDIT_shift: vt_pad, read-only data before the table, grows: the
 *               table, the virtual tables and the RTTI records move. */
using size_type = decltype(sizeof 0);
inline void *operator new(size_type, void *at) noexcept { return at; }

#ifdef EDIT_shift
#define PAD 64
#else
#define PAD 16
#endif
extern "C" __declspec(dllexport) const int vt_pad[PAD] = {2, 7, 1, 8};
static const int vt_weights[8] = {3, 1, 4, 1, 5, 9, 2, 6};
static const int vt_others[8] = {2, 7, 1, 8, 2, 8, 1, 8};

struct Base {
    virtual int f(int a) const { return a + 5; }
    virtual int g(int a) const { return a - 3; }
};
struct Shape : Base {
    int k;
    explicit Shape(int k) : k(k) {}
    __declspec(noinline) int f(int a) const override { return vt_weights[a & 7] * k; }
    int g(int a) const override { return a ^ k; }
};
extern "C" __declspec(dllexport) __declspec(noinline) Base *vt_make(void *at, int k) {
    return new (at) Shape(k);
}
extern "C" __declspec(dllexport) __declspec(noinline) int vt_direct(const Shape *s, int a) {
    return s->Shape::f(a) + 1;
}
struct Ring : Base {
    int k;
    explicit Ring(int k) : k(k) {}
    __declspec(noinline) int f(int a) const override { return vt_others[a & 7] * k; }
};
extern "C" __declspec(dllexport) __declspec(noinline) Base *vt_ring_make(void *at, int k) {
    return new (at) Ring(k);
}
extern "C" __declspec(dllexport) __declspec(noinline) int vt_ring(const Ring *r, int a) {
    return r->Ring::f(a) - 1;
}
