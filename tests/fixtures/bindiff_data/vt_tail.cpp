/* Builds of a DLL (MSVC x64) whose code stores the address of a virtual
 * table that the linker lays right before a read-only table of function
 * pointers (a C++17 inline variable, a COMDAT), whose words are
 * relocated addresses of code too.
 *   EDIT_base: the base build.
 *   EDIT_swap: the function-pointer table's last two entries swap;
 *              the virtual table does not change. */
using size_type = decltype(sizeof 0);
inline void *operator new(size_type, void *at) noexcept { return at; }

struct Base {
    virtual int f(int a) const { return a + 5; }
    virtual int g(int a) const { return a - 3; }
};
struct Shape : Base {
    int k;
    explicit Shape(int k) : k(k) {}
    int f(int a) const override { return a * k; }
    int g(int a) const override { return a ^ k; }
};
extern "C" __declspec(dllexport) __declspec(noinline) Base *vt_make(void *at, int k) {
    return new (at) Shape(k);
}
extern "C" __declspec(dllexport) __declspec(noinline) int vt_h1(int a) { return a * 3 + 1; }
extern "C" __declspec(dllexport) __declspec(noinline) int vt_h2(int a) { return a * 5 - 2; }
extern "C" __declspec(dllexport) __declspec(noinline) int vt_h3(int a) { return a ^ 0x55; }
typedef int (*vt_fn)(int);
#ifdef EDIT_swap
__declspec(dllexport) inline extern const vt_fn vt_after[3] = {vt_h3, vt_h1, vt_h2};
#else
__declspec(dllexport) inline extern const vt_fn vt_after[3] = {vt_h3, vt_h2, vt_h1};
#endif
extern "C" __declspec(dllexport) __declspec(noinline) int vt_use(int i) { return vt_after[i & 1](i); }
extern "C" __declspec(dllexport) __declspec(noinline) int vt_call(const Base *b, int a) {
    return b->f(a) + b->g(a);
}
