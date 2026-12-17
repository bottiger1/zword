/* Builds of a DLL (MSVC x64) whose code stores the address of a virtual
 * table. With RTTI on, a complete object locator's address lies in the
 * word before the table, and the locator's fields are addresses relative
 * to the image base.
 *   EDIT_base:  the base build.
 *   EDIT_shift: vt_pad, read-only data placed before the tables and the
 *               RTTI records, grows: they all move, and nothing vt_make
 *               reads changes.
 *   EDIT_slot:  Shape gains a virtual function.
 *   EDIT_order: Base declares its two virtual functions in the other
 *               order, so their slots swap. */
using size_type = decltype(sizeof 0);
inline void *operator new(size_type, void *at) noexcept { return at; }

#ifdef EDIT_shift
#define PAD 64
#else
#define PAD 16
#endif
extern "C" __declspec(dllexport) const int vt_pad[PAD] = {2, 7, 1, 8};

struct Base {
#ifdef EDIT_order
    virtual int g(int a) const { return a - 3; }
    virtual int f(int a) const { return a + 5; }
#else
    virtual int f(int a) const { return a + 5; }
    virtual int g(int a) const { return a - 3; }
#endif
};
struct Shape : Base {
    int k;
    explicit Shape(int k) : k(k) {}
    int f(int a) const override { return a * k; }
    int g(int a) const override { return a ^ k; }
#ifdef EDIT_slot
    virtual int h(int a) const { return a << k; }
#endif
};

extern "C" __declspec(dllexport) __declspec(noinline) Base *vt_make(void *at, int k) {
    return new (at) Shape(k);
}

extern "C" __declspec(dllexport) __declspec(noinline) int vt_call(const Base *b, int a) {
    return b->f(a) + b->g(a);
}

extern "C" __declspec(dllexport) __declspec(noinline) int vt_first(int i) {
    return vt_pad[i & 3];
}
