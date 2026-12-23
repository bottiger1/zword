// The callers of shapes.cpp's `poke`, each in a function with one object: no
// call before is given an address the object may be reached from.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#define INLINE __forceinline
typedef unsigned long long size_t;
// The runtime's class, for the type information of the classes below.
class type_info {
public:
    virtual ~type_info();
    void *data;
};
type_info::~type_info() {}
void operator delete(void *, size_t) {}
#else
#define EXPORT extern "C" __attribute__((visibility("default"), noipa))
#define APART __attribute__((noipa))
#define INLINE __attribute__((always_inline)) inline
typedef __SIZE_TYPE__ size_t;
#endif
inline void *operator new(size_t, void *at) noexcept { return at; }

typedef decltype(sizeof(0)) zw_size;
unsigned char zw_heap[1 << 12];
zw_size zw_used;
INLINE void *room(zw_size n) {
    void *p = zw_heap + zw_used;
    zw_used += (n + 15) & ~(zw_size)15;
    return p;
}

struct Animal {
    virtual int sound(int n) { return n; }
    virtual int weight() { return legs * 3; }
    int legs = 4;
};
struct Dog : Animal {
    int sound(int n) override { return n + legs; }
    int weight() override { return legs * 9; }
};
struct Puppy : Dog {
    int weight() override { return legs; }
};
struct Cat : Animal {
    int sound(int n) override { return n * 2 + legs; }
};

APART int poke(Animal *animal, int n) { return animal->sound(n) + animal->weight(); }
APART int relay(Animal *animal, int n) { return poke(animal, n + 1) * 3; }

EXPORT int with_dog(int k) { return poke(new (room(sizeof(Dog))) Dog, k) + 1; }
EXPORT int with_cat(int k) { return poke(new (room(sizeof(Cat))) Cat, k) + 1; }
EXPORT int with_puppy(int k) { return relay(new (room(sizeof(Puppy))) Puppy, k) + 1; }
