// Memory from operator new, and what the constructor called on it says of
// it. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#define NOINLINE __declspec(noinline)
extern "C" int _purecall() { return 0; }
#else
#define API extern "C" __attribute__((noipa))
#define NOINLINE __attribute__((noipa))
#endif
typedef decltype(sizeof 0) Size;

volatile int seen;
char room[4096];
NOINLINE void *operator new(Size bytes) { seen = (int)bytes; return room + bytes % 64; }
NOINLINE void *operator new[](Size bytes) { seen = (int)bytes; return room + bytes % 32; }
NOINLINE void operator delete(void *, Size) noexcept { seen = 1; }
NOINLINE void operator delete(void *) noexcept { seen = 2; }
NOINLINE void operator delete[](void *) noexcept { seen = 3; }
NOINLINE void operator delete[](void *, Size) noexcept { seen = 4; }
inline void *operator new(Size, void *at) noexcept { return at; }

struct Part {
    long long weight;
    int id, count;
    NOINLINE Part(int n);
};
NOINLINE Part::Part(int n) { weight = n; id = n + 1; count = seen; }
// What it adds is behind its base, and nothing else says that it is one.
struct Tail : Part {
    int extra;
    Tail(int n) : Part(n), extra(n + 9) {}
};
struct Shape {
    int id;
    NOINLINE Shape(int n);
    virtual int volume();
};
NOINLINE Shape::Shape(int n) { id = n; }
NOINLINE int Shape::volume() { return id; }
struct Square : Shape {
    int side;
    Square(int n) : Shape(n), side(n) {}
    int volume() override;
};
NOINLINE int Square::volume() { return side * 5; }
struct Counted {
    int count, limit;
    Counted(int n) : count(n), limit(9) {}
    virtual int left();
};
NOINLINE int Counted::left() { return limit - count; }
// new[] keeps the count of the elements before them.
struct Ended {
    int id;
    NOINLINE Ended();
    NOINLINE ~Ended();
};
NOINLINE Ended::Ended() { id = seen; }
NOINLINE Ended::~Ended() { seen = id; }

struct Owner {
    int count;
    Part *part;
    Counted *counted;
    Shape *shape;
    Ended *ended;
    void *any;
};
API void *other(int n) { return room + n; }

API void keep_part(Owner *o, int n) { o->part = new Part(n); o->count = n; }
API void keep_any(Owner *o, int n) {
    Part *part = new Part(n);
    part->count = 4;
    o->any = part;
}
API int read_part(int n) { Part *part = new Part(n); return part->id + part->count; }
API Counted *lazy_counted(Owner *o, int n) {
    if (!o->counted) o->counted = new Counted(n);
    return o->counted;
}
API void keep_square(Owner *o, int n) { o->shape = new Square(n); o->count = n; }
API void keep_ended(Owner *o, int n) { o->ended = new Ended[n]; o->count = n; }
// More than the class of the constructor has.
API void keep_tail(Owner *o, int n) { o->any = new Tail(n); o->count = n; }
// A part on one path only.
API void *either_part(int n) { return n > 4 ? (void *)new Part(n) : other(n); }
API void keep_either(Owner *o, int n) {
    void *made = n > 4 ? (void *)new Part(n) : (void *)new Shape(n);
    o->any = made;
}
// Numbers before the part is made in it.
API void reuse_block(Owner *o, int n) {
    int *raw = (int *)other(n);
    seen = raw[1];
    raw[3] = n;
    o->any = new (raw) Part(n);
}
