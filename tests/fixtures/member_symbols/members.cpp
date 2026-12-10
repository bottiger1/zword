// Members of polymorphic classes whose symbols name the class but do not
// prove a `this`: a static member, an unqualified member (which may be
// static as far as its symbol says), a const member (which may not), and
// a thunk, whose `this` points to a base subobject. Freestanding: no C++
// runtime is linked.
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
#define ZW_KEEP __attribute__((noinline, used))

struct Widget;

struct Handle {
    long a;
    Widget *b;
    int c;
};

struct ZW_EXPORT Widget {
    virtual ~Widget() {}
    virtual long get() { return x; }
    long x = 1;
    long y = 2;
    static Widget *from_handle(Handle *h);
    long scale(long n);
    long peek(long n) const;
};

struct ZW_EXPORT Other {
    virtual long other() { return 3; }
    long z = 4;
};

struct ZW_EXPORT Both : Widget, Other {
    long other() override;
};

// Static: its first parameter points to a Handle.
ZW_KEEP Widget *Widget::from_handle(Handle *h) { return h->c > 0 ? h->b : nullptr; }
// Non-static, but its symbol reads the same as a static member's.
ZW_KEEP long Widget::scale(long n) { return x * n + y; }
// Const: only a non-static member can be.
ZW_KEEP long Widget::peek(long n) const { return x - n; }
// Other's slot in Both's vtable holds a thunk to it.
ZW_KEEP long Both::other() { return x + z + y; }

extern "C" ZW_EXPORT long entry(Handle *h, long n) {
    Both *both = new Both;
    Widget *found = Widget::from_handle(h);
    Other *other = both;
    return both->scale(n) + both->peek(n) + other->other() + (found ? found->get() : 0);
}
