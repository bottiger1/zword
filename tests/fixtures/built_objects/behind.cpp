// Virtual calls on an object after a call that was given an address in it, or
// after its end, at which no virtual table is stored. The function called may
// get back to the object from there. `kind` tells the classes apart: 1 Round,
// 2 Tri, 3 Wait, 4 Done, 5 Reel. Run with -DMAIN, it prints the class each
// function calls.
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
struct Round : Shape {
    long b;
    long count;
    INLINE explicit Round(long b) : b(b), count(0) {}
    int kind() override { return 1; }
};
struct Tri : Shape {
    long b;
    long count;
    INLINE explicit Tri(long b) : b(b), count(1) {}
    int kind() override { return 2; }
};
struct Timer {
    long left = 0;
    long total = 0;
};
struct Wait : Shape, Timer {
    long b;
    INLINE explicit Wait(long b) : b(b) {}
    int kind() override { return 3; }
};
struct Done : Shape, Timer {
    long b;
    INLINE explicit Done(long b) : b(b) {}
    int kind() override { return 4; }
};

// From the end of an array to its elements.
APART void refill(Round *end, int n) {
    while (n-- > 0) {
        --end;
        new (end) Tri(calls);
    }
}
// From a base without a virtual function to the object.
APART void expire(Timer *timer) {
    calls++;
    new (static_cast<Wait *>(timer)) Done(calls);
}
// The address is kept by one function, and used by one that is given none.
Round *noted;
APART void note(Round *round) { noted = round; }
APART void swap_noted(int, int) { new (noted) Tri(calls); }
// Shown not to leave the member, and not shown to.
void (*unread)(long *) = 0;
APART void raise(long *count) { *count = calls; }
// The numbers fill the argument registers.
APART void counted(long *count, int, int, int, int, int) {
    ++*count;
    if (unread) unread(count);
}
struct Reel : Shape {
    long b;
    long count;
    APART Reel();
    int kind() override { return 5; }
};
Reel::Reel() : b(0), count(0) { counted(&count, 1, 2, 3, 4, 5); }

#define ROOM                              \
    alignas(16) char room[sizeof(Round)]; \
    Round *round = new (room) Round(calls); \
    touch(room);
#define KIND(at) (((Shape *)(at))->kind())

EXPORT int tri_filled() {
    alignas(16) char room[2 * sizeof(Round)];
    Round *round = new (room) Round(calls);
    new (round + 1) Round(calls);
    touch(room);
    refill(round + 2, 2);
    return KIND(room);
}
EXPORT int tri_filled_one() { ROOM refill(round + 1, 1); return KIND(room); }
EXPORT int done_expired() {
    alignas(16) char room[sizeof(Wait)];
    Wait *wait = new (room) Wait(calls);
    touch(room);
    expire(wait);
    return KIND(room);
}
EXPORT int tri_swapped() { ROOM note(round); swap_noted(1, 2); return KIND(room); }
// The object is a parameter: its caller passes what was a Round.
APART int asked(Round *round) { return KIND(round) + 1; }
EXPORT int passes_tri() { ROOM refill(round + 1, 1); return asked(round) - 1; }

// Still the first object, but only the first two are shown to be.
EXPORT int round_raised() { ROOM raise(&round->count); return KIND(room); }
EXPORT int round_noted() { ROOM note(round); return KIND(room); }
EXPORT int round_counted() { ROOM counted(&round->count, 1, 2, 3, 4, 5); return KIND(room); }
EXPORT int reel_built() {
    alignas(16) char room[sizeof(Reel)];
    new (room) Reel;
    return KIND(room);
}

#ifdef MAIN
extern "C" int printf(const char *, ...);
int main() {
#define P(f) printf(#f " %d\n", f)
    P(tri_filled()); P(tri_filled_one()); P(done_expired()); P(tri_swapped());
    P(passes_tri()); P(round_raised()); P(round_noted()); P(round_counted());
    P(reel_built());
}
#endif
