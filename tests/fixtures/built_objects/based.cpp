// Virtual calls on an object that was built again through a pointer to its
// second base, or to a member with a virtual function. `kind` tells the
// classes apart: 1 Idle, 2 Busy, 3 Slot, 4 Other. Run with -DMAIN, it prints
// the class each function calls.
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
APART void touch(void *) { calls++; }

struct Shape {
    virtual int area() { return 90 + calls * 0; }
    virtual int kind() { return 90; }
};
struct Named {
    virtual int name() { return 91 + calls * 0; }
    virtual int rank() { return 91; }
};
struct Idle : Shape, Named {
    long b;
    long count;
    INLINE explicit Idle(long b) : b(b), count(0) {}
    int kind() override { return 1; }
    int rank() override { return 5; }
};
struct Busy : Shape, Named {
    long b;
    long count;
    INLINE explicit Busy(long b) : b(b), count(1) {}
    int kind() override { return 2; }
    int rank() override { return 6; }
};

// The caller passes the second base; the cast gets back to the object.
APART void start(Named *named) {
    calls++;
    new (static_cast<Idle *>(named)) Busy(calls);
}
APART void start_later(Named *named, int n) {
    if (n >= 0) start(named);
    calls++;
}
APART void start_last(int, int, int, int, int, int, int, Named *named) { start(named); }
Named *kept;
APART void start_kept() { start(kept); }
struct Held {
    Named *at;
    long size;
};
APART void start_held(Held *held) { start(held->at); }

#define ROOM                             \
    alignas(16) char room[sizeof(Idle)]; \
    Idle *idle = new (room) Idle(calls); \
    touch(room);
#define KIND(at) (((Shape *)(at))->kind())

EXPORT int busy_base() { ROOM start(idle); return KIND(room); }
EXPORT int busy_later() { ROOM start_later(idle, calls); return KIND(room); }
EXPORT int busy_last() { ROOM start_last(1, 2, 3, 4, 5, 6, 7, idle); return KIND(room); }
EXPORT int busy_kept() { ROOM kept = idle; start_kept(); return KIND(room); }
EXPORT int busy_held() { ROOM Held held{idle, calls}; start_held(&held); return KIND(room); }
char pool[256];
EXPORT int busy_pool(int n) {
    void *room = pool + n * 64;
    Idle *idle = new (room) Idle(calls);
    touch(room);
    start(idle);
    return KIND(room);
}
// The object is a parameter: every caller passes an Idle.
EXPORT APART int busy_parameter(Idle *idle) {
    start(idle);
    return KIND(idle);
}
EXPORT int passes_idle() { ROOM return busy_parameter(idle); }

// The owner of a member with a virtual function, found from the member.
struct Slot : Shape {
    long at;
    Idle part;
    INLINE explicit Slot(long n) : at(n), part(n) {}
    int kind() override { return 3; }
};
struct Other : Shape {
    long at;
    Busy part;
    INLINE explicit Other(long n) : at(n), part(n) {}
    int kind() override { return 4; }
};
APART void owner(Idle *part) { new ((char *)part - 16) Other(calls); }
EXPORT int other_owner() {
    alignas(16) char room[sizeof(Slot)];
    Slot *slot = new (room) Slot(calls);
    touch(room);
    owner(&slot->part);
    return KIND(room);
}

// Near misses: what a function does with a member without a table, or with a
// base it leaves alone, is not taken for the object's end.
void (*unread)(long *) = 0;
APART void counted(long *count) {
    ++*count;
    if (unread) unread(count);
}
APART void looked_at(Named *named) { calls += ((long *)named)[1] * 0; }
EXPORT int idle_member() { ROOM counted(&idle->count); return KIND(room); }
EXPORT int idle_members() {
    ROOM
    counted(&idle->count);
    counted(&idle->b);
    return KIND(room);
}
EXPORT int idle_base() { ROOM looked_at(idle); return KIND(room); }

#ifdef MAIN
extern "C" int printf(const char *, ...);
int main() {
#define P(f) printf(#f " %d\n", f)
    P(busy_base()); P(busy_later()); P(busy_last()); P(busy_kept());
    P(busy_held()); P(busy_pool(1)); P(passes_idle()); P(other_owner());
    P(idle_member()); P(idle_members()); P(idle_base());
}
#endif
