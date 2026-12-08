// Classes whose objects reach functions no vtable holds: the class of
// each such function's parameter comes from what its callers pass.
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
// The C++ runtime's type-information vtables are imported (build.sh links
// an import library for them); the loader's pseudo-relocations bind them.
extern "C" void _pei386_runtime_relocator() {}
extern "C" int _purecall() { return 0; }
#else
#define ZW_EXPORT __attribute__((visibility("default")))
extern "C" void __cxa_pure_virtual() {}
#endif
#define ZW_LOCAL __attribute__((noinline, visibility("hidden")))

struct Animal {
    virtual ~Animal() {}
    virtual int sound(int n) = 0;
    virtual int weight() { return legs * 3; }
    int legs = 4;
};

struct Named {
    virtual int tag() { return 1; }
    int id = 7;
};

struct Dog;
ZW_LOCAL int groom(Dog *dog, int n);

struct Dog : Animal, Named {
    int sound(int n) override { return groom(this, n) + 1; }
    int weight() override { return legs * 9; }
    int tag() override { return id + legs; }
};

struct Puppy : Dog {
    int weight() override { return legs; }
};

struct Cat : Animal {
    int sound(int n) override { return n * 2 + legs; }
};

// Only Dog::sound calls it, with its own object.
int groom(Dog *dog, int n) { return dog->weight() + n; }

// Called with a Dog and a Cat: an Animal.
ZW_LOCAL int poke(Animal *animal, int n) { return animal->sound(n) + animal->weight(); }

// Hands its parameter on to poke.
ZW_LOCAL int relay(Animal *animal, int n) { return poke(animal, n + 1) * 3; }

extern "C" ZW_EXPORT int entry(int k) {
    Dog *dog = new Dog;
    Cat *cat = new Cat;
    Puppy *puppy = new Puppy;
    return poke(dog, k) + poke(cat, k) + relay(puppy, k) + dog->tag();
}
