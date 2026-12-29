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
struct Head { int kind, length; };
struct Body { int data[5]; };
struct Letter { Head head; Body body; };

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
ATT void show_two(const Point *p, const Point *q) { sink = p->x + q->x; }
ATT void show_links(const int *links) { sink = (float)links[3]; }
// `Head` is the first member of `Letter`, so C++ lets the callee go on to it.
ATT void send(const Head *head) {
    const Letter *letter = reinterpret_cast<const Letter *>(head);
    for (int i = 0; i < head->length; i++) sink = (float)letter->body.data[i];
}
ATT void show_body(const Body *body) { sink = (float)body->data[0]; }
ATT void place(Point *p, float at) { p->x = p->y = p->z = at; }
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
// The whole is stored member by member; only the callee knows of it.
ATT void sent(int n) {
    auto [head, body] = Letter{{n, 5}, {{1, 2, 3, 4, n}}};
    send(&head);
    show_body(&body);
}
// Two variables; nothing says how much `fill` reaches.
ATT void filled(int n) {
    Point from, to;
    fill(&from, n);
    place(&to, 1);
    show_two(&from, &to);
}
// Every callee takes just what it is given, and there are bytes between the
// two that no member of an object would leave.
ATT void apart(int n) {
    Point from, to;
    place(&from, (float)n);
    place(&to, 2);
    memset(&to, 0, sizeof to);
    show_two(&from, &to);
}
