// Two builds of one library (NEW is the second): edits that leave the
// instructions, the first bytes of a table or the text of a buffer alike.
#ifdef NEW
#define E(before, after) after
#else
#define E(before, after) before
#endif
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif
static volatile int sink;

// Every access one field, or one element, further on.
struct State { int health, armor, speed, limit, extra, spare; };
API State state = {1, 2, 3, 4, 5, 6};
API int counts[16] = {9, 8, 7, 6, 5, 4, 3, 2, 1};
API void bump(int by) {
    state.E(armor, speed) += by;
    if (by > 5) state.E(speed, limit) -= 2;
    state.E(limit, extra) = by * 3;
}
API int sum(int by) { return counts[E(1, 2)] * by + counts[E(3, 4)] * 3 - counts[E(5, 6)]; }

// A row of a table that stays where it was.
static const int cost[8] = {5, 10, 15, 20, E(25, 30), 40, 60, 80};
API int price(int level) { return level < 0 || level > 7 ? 0 : cost[level]; }

// Two buffers that start out alike, one used for the other.
static char current[16] = "none", previous[16] = "none";
API void set(int at, char to) { current[at & 15] = to; previous[(at + 1) & 15] = to + 1; }
API void set2(int at, char to) { previous[at & 15] = to; current[(at + 2) & 15] = to + 3; }
NI static int at(const char *text, int index) { sink = text[index]; return sink + index; }
API int show(int index) { return at(E(current, previous), index) + 1; }
API int both(int index) {
    return at(E(current, previous), index) + at(E(previous, current), index + 1);
}

// A later row of a table of texts.
static const char names[3][16] = {"not found", "denied", E("time out", "timed out")};
API const char *name(unsigned which) { return names[which % 3]; }

// The same in both builds, with nothing to prove.
API int plain(int left, int right) { return left * right + 3; }
