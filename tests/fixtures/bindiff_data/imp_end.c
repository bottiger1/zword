// Addresses outside the variable they are computed from: every variable is
// another module's, copied into a program with a fixed base, and e_points is
// the last object of the image.
struct point { double x, y, z; };
struct record { int a, b; char name[24]; };
extern struct point e_points[5];
extern struct record e_records[6];
extern int e_table[64];
#define FN __attribute__((noinline, noclone))

// The program's own data, which ends where the copies start.
int own[32] = {7, 8, 9};
FN int k_own(void) { return own[31] * 3; }
// The last compare is against an address before the variable, in own.
FN long u_back(const struct record *p) { long s = 1; do { --p; s = s * 3 + p->b; } while (p != e_records); return s; }
// The constant part of an index, folded into the address: before the image's
// data, past the image by little and by much.
FN int u_below(long c) { return e_table[c - 1000]; }
FN int u_above(long c) { return e_table[c + 500]; }
FN int u_far(long c) { return e_table[c + 100000]; }
// The end of the variable, which is the end of the image.
FN double u_end(const struct point *p) { double s = 0; for (; p != e_points + 5; p++) s = s * 3 + p->y; return s; }
FN long u_left(const struct point *p) { return e_points + 5 - p; }
const struct point *const limits[2] = {e_points + 5, 0};
FN const struct point *const *u_table(void) { return limits; }
// None of the variables.
FN int k_none(int c) { return c * 7 + 0x123; }

void _start(void) { for (;;) { u_end(0); u_left(0); u_table(); u_back(0); u_below(1); u_above(1); u_far(1); k_none(1); k_own(); } }
