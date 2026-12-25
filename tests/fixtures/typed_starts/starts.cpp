#include "starts.h"

API float far_off(const Point &p) { return p.x * p.y + p.z; }
API int changes(const Held &held) { return held.changes + (int)held.value.y; }
API Point &pick(Point &a, Point &b, int which) { return which ? b : a; }
API Held &pick_held(Held &a, Held &b, int which) { return which ? b : a; }

// The object, not its first member.
API float of_value(Spot *s) { return far_off(s->at.value) + 1; }
API int of_held(Spot *s) { return changes(s->at) + 1; }
// The start of what the pointer has, and a base.
API float of_first(Held *held) { return far_off(held->value) + 1; }
API float of_base(Spot *s) { return far_off(s->mark) + 1; }
API float of_mark(Mark *mark) { return far_off(*mark) + 1; }
// What a call returns by reference.
API float of_picked(Point *a, Point *b, int which) { return far_off(pick(*a, *b, which)) + 1; }
API float of_held_pick(Held *a, Held *b, int which) {
    return far_off(pick_held(*a, *b, which).value) + 1;
}
// None of these is a `Point`.
API float of_second(Spot *s) { return far_off(*(const Point *)&s->at.value.y) + 1; }
API float of_other(Spot *s) { return far_off(*(const Point *)&s->other) + 1; }
API float of_floats(Spot *s) { return far_off(*(const Point *)&s->more[0]) + 1; }
API int of_smaller(Spot *s) { return changes(*(const Held *)&s->mark) + 1; }
API int of_picked_as(Point *a, Point *b, int which) {
    return changes((const Held &)pick(*a, *b, which)) + 1;
}

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
