// Virtual calls on an object that was built in the room of another one. What
// `kind` and `rank` return tells the classes apart: 1 Round, 2 Box, 3 Paint,
// 4 Tool, 5 Saw. Run with -DMAIN, it prints the class each function calls.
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
    virtual ~Shape() { calls++; }
};
struct Round : Shape {
    long r;
    INLINE explicit Round(long r) : r(r) {}
    int area() override { return (int)r; }
    int kind() override { return 1; }
};
struct Box : Shape {
    long w;
    INLINE explicit Box(long w) : w(w) {}
    int area() override { return (int)w * 2; }
    int kind() override { return 2; }
};

// A Box is built in the room, by a pointer that is not the argument.
struct Any {
    Shape *held;
    long room[4];
};
struct Held {
    long size;
    void *at;
};
void *kept;
APART void through_held(Any *any) {
    any->held->~Shape();
    any->held = new (any->held) Box(calls);
}
APART void restart(Any *any) {
    new (any->room) Round(calls);
    touch(any);
    any->held->~Shape();
    new (any->held) Box(calls);
}
APART void **slot_of(void **at) {
    calls++;
    return at;
}
APART void handed_back(void *room) { new (*slot_of(&room)) Box(calls); }
APART void through_global(void *room) {
    kept = room;
    touch(room);
    new (kept) Box(calls);
}
APART void from_global() { new (kept) Box(calls); }
APART void through_struct(Held *held) { new (held->at) Box(held->size); }
APART void one_of(void *spare, void *room, int n) { new (n > 90 ? spare : room) Box(n); }
APART void every(void **list, int n) {
    for (int i = 0; i < n; i++) new (list[i]) Box(i);
}
APART void along(char *at, int n) {
    for (int i = 0; i < n; i++) new (at + i * sizeof(Box)) Box(i);
}
APART void last_of(int, int, int, int, int, int, int, void *room) { new (room) Box(calls); }
APART void on_some_path(void *room, int n) {
    if (n >= 0) new (room) Box(n);
}
// By the argument, but not the first one or not in the function itself.
APART void second(int n, void *room) { new (room) Box(n); }
APART void first(void *room, int n) { new (room) Box(n); }
APART void wrapped(void *room) {
    first(room, calls);
    calls++;
}

#define ROOM         \
    long room[8];    \
    new (room) Round(calls); \
    touch(room);
#define KIND(at) (((Shape *)(at))->kind())

EXPORT int box_held() {
    Any any;
    any.held = new (any.room) Round(calls);
    touch(&any);
    through_held(&any);
    return KIND(any.room);
}
EXPORT int box_restart() {
    Any any;
    any.held = new (any.room) Round(calls);
    touch(&any);
    restart(&any);
    return KIND(any.room);
}
EXPORT int box_handed_back() { ROOM handed_back(room); return KIND(room); }
EXPORT int box_global() { ROOM through_global(room); return KIND(room); }
EXPORT int box_from_global() { ROOM kept = room; from_global(); return KIND(room); }
EXPORT int box_struct() { ROOM Held held{calls, room}; through_struct(&held); return KIND(room); }
EXPORT int box_one_of() { ROOM long spare[8]; one_of(spare, room, calls); return KIND(room); }
EXPORT int box_every() { ROOM void *list[2] = {room, room}; every(list, 2); return KIND(room); }
EXPORT int box_along() { ROOM along((char *)room, 2); return KIND(room); }
EXPORT int box_last_of() { ROOM last_of(1, 2, 3, 4, 5, 6, 7, room); return KIND(room); }
EXPORT int box_some_path() { ROOM on_some_path(room, calls); return KIND(room); }
EXPORT int box_second() { ROOM second(calls, room); return KIND(room); }
EXPORT int box_wrapped() { ROOM wrapped(room); return KIND(room); }
EXPORT int round_touched() { ROOM return KIND(room); }

// Virtual calls in a loop: each comes before itself.
APART int built_and_asked(void *room, int n) {
    new (room) Box(n);
    touch(room);
    int sum = 0;
    do sum += KIND(room) + ((Shape *)room)->area() * 0;
    while (--n > 0);
    return sum;
}
EXPORT int box_asked() {
    ROOM
    calls += built_and_asked(room, 1) * 0;
    return KIND(room);
}

// The parameter of a function that rebuilds it: every caller passes a Round.
APART int rebuilds(Shape *shape) {
    first(shape, calls);
    touch(shape);
    return shape->kind();
}
APART int passes_on(Shape *shape) {
    calls++;
    return shape->kind();
}
APART int rebuilds_first(Shape *shape) {
    first(shape, calls);
    return passes_on(shape);
}
EXPORT int box_parameter() { ROOM return rebuilds((Shape *)room); }
EXPORT int box_passed_on() { ROOM return rebuilds_first((Shape *)room); }

// Objects of two scopes in the same room; the destructor of a Saw leaves the
// table of a Tool.
struct Tool {
    int n;
    int pad[3];
    INLINE explicit Tool(int n) : n(n) {}
    virtual int first() { return 91; }
    virtual int size() { return 4; }
    virtual int rank() { return 4; }
    INLINE ~Tool() {
        touch(this);
        calls -= n;
    }
};
struct Saw : Tool {
    APART explicit Saw(int n);
    int size() override { return 5; }
    int rank() override { return 5; }
    APART ~Saw();
};
Saw::Saw(int n) : Tool(n) { touch(this); }
Saw::~Saw() {
    calls += n;
    touch(this);
}
struct Paint {
    int a;
    int pad[3];
    APART explicit Paint(int n);
    APART Paint(const Paint &);
    virtual int first() { return 92; }
    virtual int size() { return 3; }
    virtual int rank() { return 3; }
};
Paint::Paint(int n) : a(n) { touch(this); }
Paint::Paint(const Paint &o) : a(o.a) { touch(this); }
APART Paint mix(int n) {
    touch(&n);
    return Paint(n);
}
APART int use(Tool *tool) {
    touch(tool);
    return tool->rank();
}
APART int poke(Paint *paint) {
    touch(paint);
    return paint->rank() + paint->size() * 0;
}
EXPORT int saw_then_paint(int n) {
    int sum = 0;
    {
        Saw saw(n);
        sum += use(&saw);
    }
    {
        Paint paint = mix(sum);
        sum = sum * 10 + poke(&paint);
    }
    return sum;
}

#ifdef MAIN
extern "C" int printf(const char *, ...);
int main() {
#define P(f) printf(#f " %d\n", f)
    P(box_held()); P(box_restart()); P(box_handed_back()); P(box_global());
    P(box_from_global()); P(box_struct()); P(box_one_of()); P(box_every());
    P(box_along()); P(box_last_of()); P(box_some_path()); P(box_second());
    P(box_wrapped()); P(round_touched()); P(box_parameter());
    P(box_passed_on()); P(box_asked()); P(saw_then_paint(1));
}
#endif
