// Addresses that lie in one object and mean another, values that only a
// name tells apart, and numbers read through a pointer to a union. Built
// with globals_places_b.cpp by MSVC (pdb/places_*.dll) and GCC
// (dwarf/places_*.so); see the README of each directory.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define APART __declspec(noinline)
extern "C" int _fltused = 0;
// What the run-time type information (/GR) asks of the runtime.
void operator delete(void *, unsigned long long) {}
class type_info {
public:
    virtual ~type_info();
};
type_info::~type_info() {}
#else
#define API extern "C" __attribute__((noipa, visibility("default")))
#define APART __attribute__((noipa))
#endif

struct Item {
    int id;
    short width;
    short style;
};

int before_i[4] = {1, 2, 3, 4};
int after_i[10] = {5, 6, 7, 8};
Item before_t[4] = {{1}};
Item after_t[10] = {{2}};
int lone = 7;

// The number in the address is in `before_*`, the element in `after_*`.
API int bias_load(long long i) { return after_i[i - 3]; }
API void bias_store(long long i, int v) { after_i[i - 3] = v; }
API int bias_member(long long i) { return after_t[i - 3].id; }
API short bias_width(long long i) { return after_t[i - 1].width; }
API int *bias_address(long long i) { return &after_i[i - 3]; }
API Item *bias_item(long long i) { return &after_t[i - 1]; }
API int bias_guard(unsigned long long i) { return i >= 3 && i <= 6 ? after_i[i - 3] : 0; }
// Compared as 32 bits, and all 64 are the index.
API int bias_part(unsigned long long i) { return (unsigned)i <= 1 ? after_i[i - 3] : 0; }
// One place of one array is as good as another.
API int plain_index(long long i) { return after_i[i]; }

// Every index the code can have is in the array.
API int near_mask(unsigned i) { return after_i[i & 7]; }
API int near_guard(unsigned i) { return i < 10 ? after_i[i] : 0; }
API short near_item(unsigned i) { return i < 10 ? after_t[i].width : 0; }
API void near_store(unsigned i, int v) { if (i < 4) before_i[i] = v; }
// The bound is not of this array: 4 to 9 are behind it.
API int far_guard(unsigned i) { return i < 10 ? before_i[i] : 0; }

// Where a loop ends is behind the array.
API int sum_items(void) {
    int sum = 0;
    for (Item *at = before_t; at < before_t + 4; at++) sum = sum * 3 + at->width;
    return sum;
}
API int *end_of(void) { return before_i + 4; }
API int is_end(int *at) { return at == before_i + 4; }

APART int same(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}
struct Shape {
    virtual int area();
    virtual int edge();
    int size;
};
int Shape::area() { return size; }
int Shape::edge() { return size + 1; }
Shape shape;
// Read-only data behind the vtable.
API int is_name(const char *name) { return same(name, "\xe9t\xe9"); }

APART int twin(int v) { return v + 1; }
APART int twin(double v) { return (int)v; }
typedef int (*OfInt)(int);
typedef int (*OfDouble)(double);
API void *pick_twin(int which) { return which ? (void *)(OfInt)twin : (void *)(OfDouble)twin; }

OfInt other_handler();
int *other_total();
APART static int handle(int v) { return v + 5; }
static int total;
API OfInt pick_handler(int which) { return which ? handle : other_handler(); }
API int *pick_total(int which) { total += which; return which ? &total : other_total(); }

union Real {
    float real;
    int bits;
};
union Wide {
    double real;
    long long bits;
};
Real *reals;
Wide *wides;
int *numbers;
API double real_of(void) { return reals->real; }
API int real_past(void) { return reals->real > 3; }
API int wide_int(void) { return (int)wides->real; }
API int number_bits(void) { return *numbers * 3; }
API double number_real(void) { return *(float *)numbers; }

#ifdef _MSC_VER
extern "C" int entry(void *, unsigned, void *) { return 1; }
#endif
