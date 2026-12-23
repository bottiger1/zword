// A library in two releases. LEVEL 2 adds a virtual function in front of
// area, so that its slot moves in every function here. Those in CHANGED have
// another text too, which is the same up to its first zero byte.
struct Shape {
    Shape();
    virtual int sides();
#if LEVEL > 1
    virtual int corners(int);
#endif
    virtual int area(int);
    int size;
};
Shape::Shape() : size(0) {}
int Shape::sides() { return size; }
#if LEVEL > 1
int Shape::corners(int x) { return size ^ x; }
#endif
int Shape::area(int x) { return size * x; }

#if LEVEL > 1
#define CHANGED(old, later) later
#else
#define CHANGED(old, later) old
#endif
#define HIDDEN extern "C" __attribute__((visibility("hidden")))

extern "C" {
void show(const char *);
void send(const void *, int);
}
HIDDEN const char fixed[] = "one\0two";
HIDDEN const char named[] = CHANGED("ab\0cd", "ab\0ce");
HIDDEN char open_text[] = CHANGED("ab\0cd", "ab\0ce");
HIDDEN const char16_t *const wide_names[] = {u"ab", CHANGED(u"cd", u"ce")};
HIDDEN const char16_t *open_names[] = {u"ab", CHANGED(u"cd", u"ce")};

extern "C" {
// Nothing else changed here.
void same_text(Shape *p) { p->area(1), show("a text"), send("list\0end", 9); }
void same_wide(Shape *p) { p->area(2), send(u"wide", 5), show("x"); }
void same_named(Shape *p) { p->area(3), send(fixed, 8); }
// Here it did.
void text_16(Shape *p) { p->area(4), send(CHANGED(u"abc", u"abd"), 4); }
void text_32(Shape *p) { p->area(5), send(CHANGED(U"xy", U"xz"), 3); }
// The linker keeps the end of this one as that of the next.
void text_end(Shape *p) { p->area(6), send(u"yz", 3), show("end"); }
void text_16_end(Shape *p) { p->area(7), send(CHANGED(u"xyz", u"xbc"), 4); }
void text_16_other(Shape *p) { p->area(7), send(u"bc", 3), show("other"); }
void zero_inside(Shape *p) { p->area(8), send(CHANGED("ab\0cd", "ab\0ce"), 5); }
void text_list(Shape *p) {
    p->area(9), send(CHANGED("read\0write\0", "read\0erase\0"), 12);
}
void zero_named(Shape *p) { p->area(10), send(named, 5); }
void zero_open(Shape *p) { p->area(11), send(open_text, 5); }
void in_table(Shape *p, int i) { p->area(12), send(wide_names[i], 3); }
void in_open_table(Shape *p, int i) { p->area(13), send(open_names[i], 3); }
}
