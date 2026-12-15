// Member functions, a static member, results returned through a hidden
// pointer and operator functions, for the PDB signature tests. Synthetic
// names only. No headers and no C runtime: see build.sh.
using size_t = decltype(sizeof 0);
typedef char *va_list;
#define va_start(ap, x) __va_start(&ap, x)
#define va_arg(ap, t) (*(t *)((ap += 8) - 8))
extern "C" void __cdecl __va_start(va_list *, ...);
extern "C" int _fltused = 0;

struct Point {
    float x, y, z;
};
struct Pair {
    int a, b;
};
struct Wide {
    long long a, b, c;
};

static char arena[4096];
static size_t used;

__declspec(noinline) void *operator new[](size_t n) {
    void *p = arena + used;
    used += n;
    return p;
}
__declspec(noinline) void operator delete[](void *p) noexcept {
    if (p == arena)
        used = 0;
}

class __declspec(dllexport) Grid {
public:
    int count;
    int limit;
    long long *cells;
    float scale;
    __declspec(noinline) int add_cell(long long value, float weight);
    __declspec(noinline) static int clamp_count(int n, int top);
    __declspec(noinline) Point corner(int k) const;
    __declspec(noinline) int sum(int n, ...);
    __declspec(noinline) void grow(int extra);
};

int Grid::add_cell(long long value, float weight) {
    if (count >= limit)
        return -1;
    cells[count] = value + (long long)(weight * scale);
    return count++;
}

int Grid::clamp_count(int n, int top) {
    return n > top ? top : n;
}

Point Grid::corner(int k) const {
    Point p;
    p.x = scale * (float)k;
    p.y = (float)count;
    p.z = (float)limit + (float)k;
    return p;
}

int Grid::sum(int n, ...) {
    va_list ap;
    va_start(ap, n);
    int total = count;
    for (int i = 0; i < n; i++)
        total += va_arg(ap, int);
    return total;
}

void Grid::grow(int extra) {
    long long *next = new long long[limit + extra];
    for (int i = 0; i < count; i++)
        next[i] = cells[i];
    delete[] cells;
    cells = next;
    limit += extra;
}

extern "C++" __declspec(dllexport) __declspec(noinline) Wide make_wide(long long seed) {
    Wide w;
    w.a = seed;
    w.b = seed * 3;
    w.c = seed ^ 0x55;
    return w;
}

extern "C++" __declspec(dllexport) __declspec(noinline) Pair make_pair(int a, int b) {
    Pair p;
    p.a = a + b;
    p.b = a - b;
    return p;
}
