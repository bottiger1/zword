// Objects the source gives no name, or an inlined function's: what the calls
// that take them and the tables stored in them say they are. Synthetic.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
void operator delete(void *, unsigned long long) {}
class type_info {
public:
    virtual ~type_info();
};
type_info::~type_info() {}
#else
#define API extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
void operator delete(void *, unsigned long) noexcept {}
#endif

struct Point {
    float x, y, z;
};

struct Ray {
    Point start;
    float pad;
    Point delta;
    int kind;
    bool straight;
    bool moves;
};

struct Hit {
    float share;
    int thing;
    Point normal;
    int part;
};

struct Tracer {
    virtual void reset();
    virtual void trace(const Ray &ray, unsigned mask, Hit *hit);
    virtual Point origin(int which) const;
    virtual int count(const struct Test &test, int from);
    int uses;
};

volatile int sink;

struct Test {
    virtual bool holds(int id) const { return id != 0; }
};

struct Above : Test {
    Above(int limit, int weight) : limit(limit), weight(weight) {}
    bool holds(int id) const override { return id > limit * weight; }
    int limit;
    int weight;
};

struct Color {
    unsigned red, green, blue, alpha;
};

NOINLINE void read_bytes(void *to, int bytes) {
    for (int i = 0; i < bytes; i++)
        ((char *)to)[i] = (char)(sink + i);
}

NOINLINE void read_angles(float *to) {
    for (int i = 0; i < 3; i++)
        to[i] = (float)(sink + i);
}

struct Filter {
    NOINLINE Filter() : count(0), kind(1) {}
    NOINLINE ~Filter() { sink = count; }
    virtual bool takes(int id) const { return id == kind; }
    NOINLINE void add(int id) {
        ids[count & 3] = id;
        count++;
    }
    int count;
    int kind;
    int ids[4];
};

struct OneFilter : Filter {
    explicit OneFilter(int id) {
        add(id);
        only = id;
    }
    bool takes(int id) const override { return id == only; }
    int only;
};

struct FarFilter : Filter {
    explicit FarFilter(float reach) : reach(reach) { add(7); }
    bool takes(int id) const override { return id > 7; }
    float reach;
};

NOINLINE int send(const Filter &filter, int id) {
    return filter.takes(id) ? filter.count : sink;
}

NOINLINE Point middle(const Point &a, const Point &b) {
    Point m;
    m.x = (a.x + b.x) * 0.5f;
    m.y = (a.y + b.y) * 0.5f;
    m.z = (a.z + b.z) * 0.5f;
    return m;
}

inline Ray ray_of(const Point &from, const Point &to) {
    Ray ray;
    ray.start = from;
    ray.pad = 0.0f;
    ray.delta.x = to.x - from.x;
    ray.delta.y = to.y - from.y;
    ray.delta.z = to.z - from.z;
    ray.kind = 5;
    ray.straight = true;
    ray.moves = false;
    return ray;
}

inline void cast(Tracer *tracer, const Point &from, const Point &to, Hit *hit) {
    tracer->trace(ray_of(from, to), 0x4001, hit);
}

// The table of the class of `*tracer` says what the call takes.
API int first_thing(Tracer *tracer, const Point *from, const Point *to) {
    Hit hit;
    cast(tracer, *from, *to, &hit);
    return hit.thing;
}

// `origin` returns in memory, the place behind the object; `middle` first.
API float spread(Tracer *tracer, const Point *a, const Point *b) {
    float z = tracer->origin(3).z;
    Point m = middle(*a, *b);
    sink = (int)m.x;
    return z + m.y;
}

// Only the constructor of the base is called.
API int to_one(int id) {
    return send(OneFilter(id), id);
}

// Two classes, one after the other, in one place.
API int to_either(int id) {
    if (id > 100)
        return send(FarFilter(2.0f), id);
    return send(OneFilter(id), id);
}

// A `Filter` itself.
API int to_any(int id) {
    return send(Filter(), id);
}

API int above(Tracer *tracer, int limit) { return tracer->count(Above(limit, 4), 1); }

// From here on the place is another object's, whose address goes to a
// parameter that does not name its class: after the temporary, or in the
// other branch.
API int above_and_color(Tracer *tracer, int limit) {
    int found = tracer->count(Above(limit, 4), 0);
    Color color;
    read_bytes(&color, sizeof color);
    return found + color.red + color.green * color.blue + color.alpha;
}

API float above_or_angles(Tracer *tracer, int limit) {
    if (limit) {
        float angles[3];
        read_angles(angles);
        return angles[0] + angles[1] * angles[2];
    }
    return (float)tracer->count(Above(3, 4), 0);
}

API float origin_or_angles(Tracer *tracer, int which) {
    if (which) {
        float angles[3];
        read_angles(angles);
        return angles[0] + angles[1] * angles[2];
    }
    Point at = tracer->origin(3);
    return at.x + at.y;
}

// Only stored and loaded.
API int above_or_table(Tracer *tracer, int which) {
    if (which > 4) {
        int table[4] = {which, 1, 2, 3};
        table[which & 3] = sink;
        return table[tracer->uses & 3] + table[1];
    }
    return tracer->count(Above(3, 4), 0);
}

int Tracer::count(const Test &test, int from) {
    int found = 0;
    for (int i = from; i < uses; i++)
        found += test.holds(i);
    return found;
}

void Tracer::reset() { uses = 0; }
void Tracer::trace(const Ray &ray, unsigned mask, Hit *hit) {
    hit->share = ray.delta.x;
    hit->thing = (int)mask + ray.kind;
    uses++;
}
Point Tracer::origin(int which) const {
    Point p = {(float)which, (float)uses, 1.0f};
    return p;
}
