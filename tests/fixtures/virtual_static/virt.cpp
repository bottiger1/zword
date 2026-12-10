// Virtual calls through `this` of a method whose class only the vtables
// that hold it give: a static type, never the class of the object proven.
// Freestanding: no C++ runtime is linked.
typedef decltype(sizeof(0)) zw_size;
static unsigned char zw_heap[1 << 12];
static zw_size zw_used;
void *operator new(zw_size n) {
    void *p = zw_heap + zw_used;
    zw_used += (n + 15) & ~(zw_size)15;
    return p;
}
void operator delete(void *) noexcept {}
void operator delete(void *, zw_size) noexcept {}
#if defined(_WIN32)
#define ZW_EXPORT __declspec(dllexport)
extern "C" void _pei386_runtime_relocator() {}
extern "C" int _purecall() { return 0; }
#else
#define ZW_EXPORT __attribute__((visibility("default")))
extern "C" void __cxa_pure_virtual() {}
#endif
#define ZW_LOCAL __attribute__((noinline, visibility("hidden")))

// No class in the image overrides `volume`, but `Crate::total` still calls
// it through the vtable: a class another image derives could.
struct Crate {
    virtual ~Crate() {}
    virtual int volume() const { return side * side * side; }
    virtual int total(int n) const { return volume() * n + 1; }
    int side = 2;
};

// The object is made here: its class is known exactly.
ZW_LOCAL Crate *make(int side) {
    Crate *crate = new Crate;
    crate->side = side;
    return crate;
}

extern "C" ZW_EXPORT int entry(int k) {
    Crate *crate = make(k);
    return crate->total(k);
}
