// Built with MSVC (C++20), see build.sh. A PDB names the parts of a
// structured binding as variables of their own. They are still the parts of
// one object, which a callee may reach whole from the address of the first.
typedef unsigned long long size_t;
extern "C" void *memset(void *, int, size_t);
extern "C" int _fltused = 0;
#pragma function(memset)
extern "C" void *memset(void *to, int value, size_t count) {
    for (size_t i = 0; i < count; i++) ((char *)to)[i] = (char)value;
    return to;
}
#define ATT extern "C" __declspec(dllexport) __declspec(noinline)

struct Point { float x, y, z; };
struct Plane { float a, b, c, d; };
struct Cell { int row, column; };

extern "C" volatile float sink = 0;

// 0x28 bytes, too many for a register: the caller gives the place.
struct Mesh {
    Point corners[2];
    int links[4];
    __declspec(noinline) Mesh(int n) {
        for (int i = 0; i < 2; i++) { corners[i].x = (float)(n + i); corners[i].y = 2; corners[i].z = 3; }
        for (int i = 0; i < 4; i++) links[i] = n + i;
    }
    __declspec(noinline) ~Mesh() { sink = corners[1].x; }
};

// `Wipe<Span>::wipe` knows no more of its object than that it is empty.
template <class T> struct Wipe {
    __declspec(noinline) void wipe() { memset(static_cast<T *>(this), 0, sizeof(T)); }
};
struct Span : Wipe<Span> { Point from; Point to; __declspec(noinline) Span() { from.x = to.x = 1; } };
struct Ends { Point from; Point to; __declspec(noinline) Ends(int n) { from.x = (float)n; to.x = 1; } };

ATT Mesh make_mesh(int n) { return Mesh(n); }
ATT void show(const Point &p) { sink = p.x + p.z; }
ATT void show_plane(const Plane &p) { sink = p.a + p.d; }
ATT void show_two(const Point *p, const Point *q) { sink = p->x + q->x; }
ATT void show_links(const int *links) { sink = (float)links[3]; }
ATT void show_cells(const Cell *cells, int count) { for (int i = 0; i < count; i++) sink = (float)cells[i].row; }
ATT void set_cell(Cell &cell, int n) { cell.row = n; cell.column = n + 1; }
ATT void place(Point *p, float at) { p->x = p->y = p->z = at; }
ATT void place_plane(Plane &p, float at) { p.a = p.b = p.c = p.d = at; }
ATT void fill(void *bytes, int count) { memset(bytes, 0, count); }

// The callee returns the object at the address of `corners`.
ATT void returned(int n) {
    auto [corners, links] = make_mesh(n);
    show_two(&corners[0], &corners[1]);
    show_links(links);
}
// A constructor of the whole.
ATT void constructed(int n) {
    auto [from, to] = Ends(n);
    show(from);
    show(to);
}
// By an empty base of the whole.
ATT void wiped() {
    auto [from, to] = Span();
    reinterpret_cast<Span &>(from).wipe();
    show(from);
    show(to);
}
// Two variables; nothing says how much of the first `fill` reaches.
ATT void filled(int n) {
    Point from;
    Plane plane;
    fill(&from, n);
    place_plane(plane, 1);
    show(from);
    show_plane(plane);
}
// Two of a type, side by side: the names of the elements of an array would
// look the same, and there a pointer goes from the first to the next.
ATT void rowed(int n) {
    Cell first, second;
    set_cell(first, n);
    set_cell(second, 2);
    show_cells(&first, 1);
    sink = (float)second.column;
}
// Every callee takes just what it is given.
ATT void apart(int n) {
    Point from;
    Plane plane;
    place(&from, (float)n);
    place_plane(plane, 2);
    memset(&plane, 0, sizeof plane);
    show(from);
    show_plane(plane);
}
