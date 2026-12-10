// Static member functions that return a class in memory, and a member
// function, for the class layer's placement of the object parameter.
// Built by build.sh.

#define NOINLINE __attribute__((noinline))
#define HIDDEN __attribute__((visibility("hidden")))

struct Triple {
    long a, b, c;
};

struct __attribute__((visibility("default"))) Box {
    long v;
    Box();
    virtual ~Box();
    virtual long get();
    long add(long n);
    // Returns its second location, which holds no result.
    char *fill(char *out);
    // Exported: its result pointer comes back in RAX.
    static Triple make(int n);
    // Hidden, and its one caller ignores RAX.
    HIDDEN static Triple build(int n);
};

NOINLINE Box::Box() : v(1) {}
NOINLINE Box::~Box() {}
NOINLINE long Box::get() { return v; }
NOINLINE long Box::add(long n) { return v += n; }
NOINLINE char *Box::fill(char *out) {
    out[0] = (char)v;
    return out;
}

NOINLINE Triple Box::make(int n) {
    Triple t;
    t.a = n;
    t.b = n * 2;
    t.c = n * 3;
    return t;
}

NOINLINE Triple Box::build(int n) {
    Triple t;
    t.a = n + 1;
    t.b = n * 5;
    t.c = n * 7;
    return t;
}

extern "C" __attribute__((visibility("default"))) long use(int n) {
    Triple t = Box::build(n);
    Box box;
    char c[1];
    box.fill(c);
    return t.a + t.c + box.get() + box.add(n) + c[0];
}
