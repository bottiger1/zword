// Functions that write the address of a virtual table: some build the object
// their first argument points to, others an object of their own.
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

int calls;

struct Visitor {
    virtual int visit(int value) { return value; }
    virtual int done() { return 0; }
    virtual int rank() { return 1; }
    virtual int last() { return 2; }
};

struct Finder : Visitor {
    int wanted, found;
    explicit Finder(int wanted) : wanted(wanted), found(0) {}
    int visit(int value) override { return found |= value == wanted; }
    int done() override { return found; }
    int rank() override { return found + 7; }
    int last() override { return wanted + 9; }
};

// Its constructor is part of the functions that use it, also at -O0.
struct Probe : Finder {
    INLINE explicit Probe(int wanted) : Finder(wanted) {}
    int rank() override { return found + 8; }
};

struct Item {
    virtual int first() { return 3; }
    virtual int each(Visitor *) { return 4; }
    virtual int rank() { return 5; }
    virtual int last() { return 6; }
    Item *next;
    Visitor *child;
    long gap;
    char room[32];
};

struct Board : Visitor {
    int count;
    int cells[6];
    explicit Board(int count) : count(count) {
        for (int i = 0; i < count; i++) cells[i] = i * calls;
    }
    int visit(int value) override { return cells[value]; }
    int rank() override { return count; }
};

APART void touch(void *) { calls++; }

// An object in the function's own frame.
APART int scan(Item *item) {
    Finder finder(calls);
    item->each(&finder);
    return finder.found;
}

APART int probe(Item *item) {
    Probe probe(calls);
    item->each(&probe);
    return probe.found;
}

// A member of what the argument points to.
APART void fill(Item *item) { new (item->room) Finder(calls); }

// An object the argument is given a pointer to.
alignas(16) char pool[4096];
int used;
APART void *take(size_t size) {
    void *at = pool + used;
    used += (int)size + 15 & ~15;
    return at;
}
APART void adopt(Item *item) { item->child = new (take(sizeof(Finder))) Finder(calls); }

// The object itself, on some paths.
APART void refit(void *at, int wanted) {
    if (wanted > 9) new (at) Finder(wanted);
}

// The object itself, on every path.
APART void put_finder(void *at, int wanted) { new (at) Finder(wanted); }
APART void put_board(void *at, int count) { new (at) Board(count); }
APART void put_either(void *at, int count) {
    if (count > 3)
        new (at) Board(count);
    else
        new (at) Board(3);
    touch(at);
}

// Calls on the parameter: it is no Finder.
EXPORT int after_scan(Item *item) {
    if (scan(item)) return 1;
    return item->rank();
}
EXPORT int after_probe(Item *item) {
    if (probe(item)) return 1;
    return item->rank();
}
EXPORT int after_own(Item *item) {
    Finder finder(calls);
    item->each(&finder);
    if (finder.found) return 1;
    return item->rank() * item->last();
}
EXPORT int after_second(Visitor *other, Item *item) {
    if (scan(item)) return other->rank();
    return item->rank() + other->last();
}
EXPORT int after_fill(Item *item) {
    fill(item);
    return item->rank();
}
EXPORT int after_adopt(Item *item) {
    adopt(item);
    return item->rank();
}
EXPORT int after_refit(Visitor *at) {
    refit(at, calls);
    return at->rank();
}

// Calls on an object the function has built.
EXPORT int on_own() {
    Finder finder(calls);
    Visitor *at = &finder;
    return at->rank();
}
EXPORT int on_finder() {
    long room[8];
    put_finder(room, calls);
    return ((Visitor *)room)->rank();
}
EXPORT int on_finder_later() {
    long room[8];
    put_finder(room, calls);
    touch(room);
    return ((Visitor *)room)->last();
}
EXPORT int on_board() {
    long room[8];
    put_board(room, calls);
    return ((Visitor *)room)->rank();
}
EXPORT int on_either() {
    long room[8];
    put_either(room, calls);
    return ((Visitor *)room)->rank();
}
EXPORT int on_member() {
    long room[16];
    fill((Item *)room);
    return ((Visitor *)((Item *)room)->room)->rank();
}
