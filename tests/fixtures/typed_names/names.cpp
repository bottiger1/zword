// Members and virtual functions whose address alone does not give the name.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define KEPT __attribute__((noinline))
#endif
typedef long long i64;

// A table each in two bases, the destructor's place in the second one.
struct First {
    virtual int first(int);
    virtual int second(int);
};
struct Gone {
    virtual int gone(int);
    virtual ~Gone();
};
struct Implicit : First, Gone {
    int own;
};
struct Declared : First, Gone {
    int own;
    ~Declared();
};
struct Early {
    virtual ~Early();
    virtual int early(int);
};
struct Later : First, Early {
    int own;
    virtual int later(int);
};
API int implicit_second(Implicit *a) { return a->second(3) + 1; }
API int declared_second(Declared *a) { return a->second(3) + 1; }
API int later_first(Later *a) { return a->first(3) + 1; }
API int later_later(Later *a) { return a->later(3) + 1; }

// The table is loaded before the object is another one.
struct Shape {
    int id;
    virtual int area(int);
    virtual int scale(int);
};
struct Node : Shape {
    Node *next;
    virtual int visit(int);
};
typedef int (*Visit)(Node *, int);
API int old_table(Node *node) {
    int sum = 0;
    while (node) {
        Visit *table = *(Visit **)node;
        node = node->next;
        if (node) sum += table[2](node, sum);
    }
    return sum;
}
API int same_table(Node *node, int (*more)(int)) {
    Visit *table = *(Visit **)node;
    int by = more(3);
    return table[2](node, by) + by;
}

// What else a class may call `id`.
struct Base {
    int id, far;
};
struct Plain : Base {
    int own;
};
struct Counted : Base {
    static int id;
    int own;
};
struct Below : Counted {
    int more;
};
struct Listed : Base {
    enum { id = 9 };
    int own;
};
struct Named : Base {
    enum Kind { id = 9 };
    int own;
};
struct Asked : Base {
    int id() { return own; }
    int own;
};
struct Typed : Base {
    struct id {
        int x;
    };
    int own;
};
int Counted::id = 5;
API int plain_id(Plain *p) { return p->id + p->own; }
API int counted_id(Counted *p) { return p->Base::id * 7 + Counted::id + p->own; }
API int counted_far(Counted *p) { return p->far + p->own; }
API void below_id(Below *p, int v) {
    p->Base::id = v;
    p->more = v + 1;
}
API int listed_id(Listed *p) { return p->Base::id + p->own; }
API int named_id(Named *p) { return p->Base::id + p->own; }
API int asked_id(Asked *p) { return p->Base::id + p->own; }
API int typed_id(Typed *p) { return p->Base::id + p->own; }

// An integer 0 is stored from the register that is cleared for `at`.
struct Mixed {
    i64 n;
    float left[8];
    unsigned count[8];
    float at[4];
};
struct Two {
    i64 n;
    double left[8];
    i64 count[8];
    double at[4];
};
API i64 clear_count(Mixed *m, i64 i, int j) {
    m->count[i - 1] = 0;
    return (i64)m->at[j];
}
API i64 clear_two(Two *m, i64 i, int j) {
    m->count[i - 1] = 0;
    return (i64)m->at[j];
}

// Arrays one after the other.
struct Halves {
    int n;
    int low[8];
    int high[8];
    int end;
};
API int high_guarded(Halves *h, i64 i) {
    if (i < 8 || i > 15) return -1;
    return h->high[i - 8] * 3;
}
API int low_guarded(Halves *h, i64 i) {
    if (i < 0 || i > 7) return -1;
    return h->low[i] * 3;
}
API int low_any(Halves *h, i64 i) { return h->low[i] * 3; }
KEPT int take(int v) { return v * 7 ^ (v >> 3); }
API int high_loop(Halves *h) {
    int sum = 0;
    for (i64 i = 8; i < 16; i++) sum += take(h->high[i - 8]) + (int)i;
    return sum;
}
API int whole_loop(Halves *h, int k) {
    int sum = 0;
    for (i64 i = 0; i < 16; i++) sum += take(i < 8 ? h->low[i] : h->high[i - 8]) ^ (int)i * k;
    return sum;
}
struct Row {
    int a, b, c, d;
};
struct Spot {
    float x, y, z, w;
};
struct Kinds {
    i64 n;
    Row rows[4];
    Spot spots[4];
    Row last[4];
};
API float spot_y(Kinds *k, i64 i) { return k->spots[i - 4].y; }
API int last_c(Kinds *k, i64 i) { return k->last[i - 4].c; }
API float spot_w(Kinds *k, i64 i) { return k->spots[i].w; }

// Defined so that both compilers write the tables and the whole types.
int First::first(int k) { return k; }
int First::second(int k) { return k + 1; }
int Gone::gone(int k) { return k; }
Gone::~Gone() {}
Declared::~Declared() { own = 0; }
Early::~Early() {}
int Early::early(int k) { return k; }
int Later::later(int k) { return k + own; }
int Shape::area(int k) { return k * id; }
int Shape::scale(int k) { return k + id; }
int Node::visit(int k) { return k; }
Implicit implicit;
Declared declared;
Later later;
Node node;

void operator delete(void *) noexcept {}
void operator delete(void *, decltype(sizeof 0)) noexcept {}
extern "C" int _fltused = 0;
#ifdef _MSC_VER
extern "C" int atexit(void (*)(void)) { return 0; }
#else
extern "C" int __cxa_atexit(void (*)(void *), void *, void *) { return 0; }
extern "C" void *__dso_handle = 0;
#endif
