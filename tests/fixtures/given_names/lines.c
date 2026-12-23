// Functions with results, without, and a caller, described with types and
// without them.
struct item { long count; int kind; };
__attribute__((noinline)) void reset(struct item *i) { i->count = 1; }
__attribute__((noinline)) long triple(struct item *i) { return i->count * 3; }
void nothing(void) { }
long caller(struct item *i) { reset(i); return triple(i) + 1; }
int state;
__attribute__((noinline)) long lone(void) { return state * 5L; }
__attribute__((noinline)) long handed(void) { state++; return lone(); }
long after(void) { return handed() + 1; }
void pick(struct item *i, int k)
{
    switch (k) {
    case 0: i->count = 5; break;
    case 1: i->kind = 7; break;
    case 2: i->count ^= 3; break;
    case 3: i->kind += 9; break;
    case 4: i->count = i->kind; break;
    case 5: i->kind = 2; break;
    }
}
