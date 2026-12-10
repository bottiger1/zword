// An exported function whose only caller in the image passes a Dog and
// ignores its result. The library is linked with its read-only data,
// the dynamic symbol table included, in the executable segment
// (`--no-rosegment`), as gold and older GNU ld link without
// `-z separate-code`. Freestanding: no C++ runtime is linked.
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
extern "C" void __cxa_pure_virtual() {}
#define ZW_EXPORT extern "C" __attribute__((noinline, visibility("default")))

struct Animal {
    virtual ~Animal() {}
    virtual int sound(int n) = 0;
    int legs = 4;
};

struct Dog : Animal {
    int sound(int n) override { return n + legs; }
};

// Called from outside the library too, with other animals, for its result.
ZW_EXPORT int poke(Animal *animal, int n) { return animal->sound(n) * 3; }

ZW_EXPORT int feed(int k) {
    poke(new Dog, k);
    return k + 1;
}
