// A function whose parameter's class rests on 60 functions' summaries:
// `poke` is called by 20 relays, each of which hands on its own parameter
// and is called by two exported functions that each pass a new Dog.
// Freestanding: no C++ runtime is linked.
typedef decltype(sizeof(0)) zw_size;
static unsigned char zw_heap[1 << 14];
static zw_size zw_used;
void *operator new(zw_size n) {
    void *p = zw_heap + zw_used;
    zw_used += (n + 15) & ~(zw_size)15;
    return p;
}
void operator delete(void *) noexcept {}
void operator delete(void *, zw_size) noexcept {}
extern "C" void __cxa_pure_virtual() {}
#define ZW_EXPORT extern "C" __attribute__((visibility("default")))
#define ZW_LOCAL __attribute__((noinline, visibility("hidden")))

struct Animal {
    virtual ~Animal() {}
    virtual int sound(int n) = 0;
    int legs = 4;
};

struct Dog : Animal {
    int sound(int n) override { return n + legs; }
};

ZW_LOCAL int poke(Animal *animal, int n) { return animal->sound(n) * 3; }

#define RELAY(i)                                                                         \
    ZW_LOCAL int relay_##i(Animal *animal, int n) { return poke(animal, n + i) ^ (i * 7); } \
    ZW_EXPORT int first_##i(int k) { return relay_##i(new Dog, k); }                     \
    ZW_EXPORT int second_##i(int k) { return relay_##i(new Dog, k * 5) + 1; }

RELAY(0) RELAY(1) RELAY(2) RELAY(3) RELAY(4) RELAY(5) RELAY(6) RELAY(7) RELAY(8) RELAY(9)
RELAY(10) RELAY(11) RELAY(12) RELAY(13) RELAY(14) RELAY(15) RELAY(16) RELAY(17) RELAY(18)
RELAY(19)
