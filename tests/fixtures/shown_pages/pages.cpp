// Functions whose text is decided over the whole of them. `sink` and the
// functions that find something are opaque; the lines between a value and its
// last use are there to be longer than a page.
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

struct item { int kind; int level; int score; };
struct node { int number; int other; int weight; };
struct board { int counted; int limit; };
struct place { float x; float y; float z; int held; };

extern "C" {
int _fltused;
volatile int last;
item items[8];
node nodes[8];
APART item *find_item(int k) { last = k; return last & 64 ? 0 : &items[last & 7]; }
APART node *find_node(int k) { last = k; return last & 32 ? 0 : &nodes[last & 7]; }
APART void use_item(item *at, int k) { at->score += k; last = k; }
APART void sink(int a) { last = a; }
APART void fill(place *at, int k) { at->x = at->y = (float)k; at->held = k; last = k; }
}

#define FOUR(b, n) \
    b->counted += b->limit; sink(n); b->counted ^= b->limit; sink(n + 1); \
    b->counted -= b->limit; sink(n + 2); b->counted |= b->limit; sink(n + 3);
#define MANY(b, n) FOUR(b, n) FOUR(b, n + 10) FOUR(b, n + 20) FOUR(b, n + 30) FOUR(b, n + 40)

// The compiler keeps `from` and then `at` in one register. `at` is read
// again after all the lines.
API void two_kinds(int k, board *b) {
    node *from = find_node(k);
    if (from) from->weight = k;
    if (from == 0 || k > 9) return;
    item *at = find_item(k);
    if (!at) return;
    at->level = k;
    MANY(b, 100)
    use_item(at, k);
    at->score = k;
}

// An object in the frame, whose members are read after all the lines.
API int in_frame(int k, board *b) {
    place here;
    fill(&here, k);
    sink((int)here.x);
    MANY(b, 200)
    if (here.held > b->limit) sink((int)here.y);
    return here.held + b->counted;
}

// A loop first, a choice last.
API int looped(int k, board *b) {
    int total = 0;
    for (int i = 0; i < b->limit; i++) {
        total += items[i & 7].score;
        sink(total);
    }
    MANY(b, 300)
    if (total > k) return total;
    return k > b->counted ? k : b->counted;
}
