// Constructors and destructors whose vtable stores name their class. Built by build.sh; see README.md.
#ifdef _WIN32
#define API extern "C" __declspec(dllexport) NOINLINE
#else
#define API extern "C" __attribute__((visibility("default"))) NOINLINE
#endif
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noinline))
#endif

volatile int trace;

// Single inheritance: the constructors are inlined where the objects are made.
struct Shape {
    int id;
    Shape() : id(1) { trace = 1; }
    virtual ~Shape() { trace = 2; }
    virtual int area() { return id; }
};
struct Circle : Shape {
    int radius;
    Circle(int r) : radius(r) { trace = 3; }
    ~Circle() override { trace = 4; }
    int area() override { return radius * radius * 3; }
};

// Multiple inheritance: a table for the Label at offset 0x10 as well.
struct Label {
    long long text;
    Label() : text(5) { trace = 5; }
    virtual ~Label() { trace = 6; }
    virtual long long length() { return text; }
};
struct Button : Shape, Label {
    Button() { trace = 7; }
    ~Button() override { trace = 8; }
    int area() override { return id + 7; }
    long long length() override { return text + 8; }
};

// Virtual inheritance.
struct Left : virtual Shape {
    int left;
    NOINLINE Left() : left(9) { trace = 9; }
    int area() override { return left; }
};
struct Right : virtual Shape {
    int right;
    NOINLINE Right() : right(10) { trace = 10; }
    virtual int turn() { return right; }
};
struct Both : Left, Right {
    NOINLINE Both() { trace = 11; }
    int area() override { return left + right; }
    int turn() override { return left - right; }
};

template <class T> struct Holder {
    T value;
    Holder(T v) : value(v) { trace = 12; }
    virtual ~Holder() { trace = 13; }
    virtual T get() { return value; }
};

namespace {
struct Hidden {
    int secret;
    Hidden(int s) : secret(s) { trace = 14; }
    virtual ~Hidden() { trace = 15; }
    virtual int peek() { return secret + 14; }
};
} // namespace

extern "C" void keep(void *object); // other.cpp

API void make_circle(int value) {
    Circle circle(value);
    keep(&circle);
}
API void make_button() {
    Button button;
    keep(&button);
}
API void make_left() {
    Left left;
    keep(&left);
}
API void make_both() {
    Both both;
    keep(&both);
}
API void make_holders(int value) {
    Holder<int> whole(value);
    keep(&whole);
    Holder<double> part(value * 0.5);
    keep(&part);
}
API void make_hidden(int value) {
    Hidden hidden(value);
    keep(&hidden);
}
void make_other(int value); // other.cpp
API void make_other_hidden(int value) { make_other(value); }
// A class of a function.
API void make_local(int value) {
    struct Inner {
        int part;
        Inner(int p) : part(p) {}
        virtual int whole() { return part + 18; }
    };
    Inner inner(value);
    keep(&inner);
}
