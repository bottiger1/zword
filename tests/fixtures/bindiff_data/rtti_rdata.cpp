/* Two builds (EDIT_base, EDIT_next) of a DLL whose read-only data holds
 * MSVC RTTI: a class with virtual functions has a complete object locator
 * before its virtual table. EDIT_next changes the entries of a table the
 * code reads, an entry of a table placed among the RTTI records (in their
 * section, .rdata$r, just before the locators), and the stack frame of
 * t_frame (so its unwind record and the code addresses after it), and
 * nothing t_make, t_call or t_keep reads. */
using size_type = decltype(sizeof 0);
inline void *operator new(size_type, void *at) noexcept { return at; }

struct Base {
    virtual int f(int a) const { return a; }
};
struct Shape : Base {
    int k;
    explicit Shape(int k) : k(k) {}
    int f(int a) const override { return a * k; }
};

extern "C" __declspec(dllexport) __declspec(noinline) Base *t_make(void *at, int k) {
    return new (at) Shape(k);
}

extern "C" __declspec(dllexport) __declspec(noinline) int t_call(const Base *b, int a) {
    return b->f(a);
}

static const int kept[8] = {3, 1, 4, 1, 5, 9, 2, 6};

extern "C" __declspec(dllexport) __declspec(noinline) int t_keep(int i) {
    return kept[i & 7];
}

#ifdef EDIT_next
static const int table[8] = {10, 20, 30, 40, 50, 60, 70, 81};
#else
static const int table[8] = {10, 20, 30, 40, 50, 60, 70, 80};
#endif

extern "C" __declspec(dllexport) __declspec(noinline) int t_table(int i) {
    return table[i & 7];
}

#pragma section(".rdata$r", read)
#ifdef EDIT_next
__declspec(allocate(".rdata$r")) static const int beside[4] = {7, 7, 7, 8};
#else
__declspec(allocate(".rdata$r")) static const int beside[4] = {7, 7, 7, 7};
#endif

extern "C" __declspec(dllexport) __declspec(noinline) int t_beside(int i) {
    return beside[i & 3];
}

extern "C" __declspec(dllexport) __declspec(noinline) int t_frame(volatile int *out, int n) {
#ifdef EDIT_next
    volatile int local[200];
#else
    volatile int local[20];
#endif
    for (int i = 0; i < n && i < 20; i++)
        local[i] = out[i] * 3;
    return local[n & 15];
}
