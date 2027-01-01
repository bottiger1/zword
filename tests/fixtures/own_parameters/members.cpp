// Member functions of classes the image describes (vtables with type
// information). Built by build.sh.
struct Sink {
    virtual void begin();
    virtual void take(int value);
    int number;
};

struct Other {
    Sink *sink;
    int count;
};

#ifdef __GNUC__

// The symbols of the static members read as those of methods do. A remainder
// is computed on one path, and the method called may take what is left over.
struct Holder {
    virtual void counted();
    int count;
    static int noread(Sink *sink, Other *other);
    static int taken(Other *other, int value);
};

void Holder::counted() { count++; }

int Holder::noread(Sink *sink, Other *other) {
    if (other->count > 5)
        other->count = other->count % 7;
    sink->begin();
    return 1;
}

int Holder::taken(Other *other, int value) {
    if (other->count > 5)
        other->count = other->count % 7;
    other->sink->take(value);
    return 3;
}

// A `const` member: its symbol says that it has an object.
struct Shelf {
    virtual int looked(Other *other) const;
    int first, second;
};

int Shelf::looked(Other *other) const {
    if (other->count > 5)
        other->count = other->count % 7;
    other->sink->take(second);
    return first;
}

#else

// The class of the type information, without the C++ runtime.
extern "C" const void *const type_table[1] = {};
#pragma comment(linker, "/alternatename:??_7type_info@@6B@=type_table")

extern "C" __declspec(dllexport) int state;
int state;
extern "C" __declspec(dllexport) int last;
int last;

extern "C" __declspec(dllexport) __declspec(noinline) void enable(bool on) {
    state += on ? 3 : 7;
    if (state == 9)
        enable(!on);
}

// `run` ignores its object: `mov cl, 1` writes over it.
struct Issue {
    int first;
    virtual void name(int value);
    virtual void run();
    virtual void keep();
    int second;
};
void Issue::name(int value) { first = value; }
void Issue::run() { enable(true); }
void Issue::keep() { second = first; }

// The only method of its class.
struct Lone {
    virtual void alone();
    int first;
};
void Lone::alone() {
    enable(true);
    last = 4;
}

inline void *operator new(decltype(sizeof 0), void *place) { return place; }
extern "C" __declspec(dllexport) void make(void *issue, void *lone) {
    new (issue) Issue;
    new (lone) Lone;
}

#endif
