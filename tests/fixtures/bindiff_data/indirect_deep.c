/* indirect_deep.c: data that leads to a function through several objects.
   G is n_get, an indirect function, in builds 1 and 6.
   2: G is n_pick, the resolver of n_get.
   3: G is n_two, another indirect function with that resolver, which
      returns the two implementations in turn.
   4: G is an ordinary function.
   5: G is another ordinary function, and side[0] differs.
   6: only d_other differs. */
#define N __attribute__((noinline))
typedef long (*F)(long);
static int turn;
static N long one(long x) { return x + 5; }
static N long two(long x) { return x * 6; }
F n_pick(void) { return turn++ & 1 ? one : two; }
long n_get(long) __attribute__((ifunc("n_pick")));
static long n_two(long) __attribute__((ifunc("n_pick")));
N long plain(long x) { return x * 31 - 8; }
N long other(long x) { return x ^ 3108; }
#if EDIT == 2
#define G ((F)(void *)n_pick)
#elif EDIT == 3
#define G n_two
#elif EDIT == 4
#define G plain
#elif EDIT == 5
#define G other
#else
#define G n_get
#endif
N long k_call(long x) { return n_get(x) * 3; }
N long k_two(long x) { return n_two(x) * 5; }
N long d_call(long x) { return G(x) + x; }

struct ops { F f; long k; };
struct dev { const struct ops *ops; long id; };
struct bus { long id; const struct dev *dev; };
static const struct ops my_ops = { G, 3 };
static const struct dev my_dev = { &my_ops, 41 };
static const struct bus my_bus = { 7, &my_dev };
N long use_dev(const struct dev *d, long x) { return d->ops->f(x) + d->id; }
N long use_bus(const struct bus *b, long x) { return b->dev->ops->f(x) + b->id; }
/* Two and three pointers away. */
N long d_dev(long x) { return use_dev(&my_dev, x) + 2; }
N long d_bus(long x) { return use_bus(&my_bus, x) + 4; }
static const struct dev *const volatile held = &my_dev;
N long d_held(long x) { return held->ops->f(x); }

/* Objects that lead back to each other. */
struct ring { const struct ring *next; F f; };
static const struct ring ring_b;
static const struct ring ring_a = { &ring_b, one };
static const struct ring ring_b = { &ring_a, G };
N long use_ring(const struct ring *r, long x) { return r->next->f(x) + r->next->next->f(x); }
N long d_ring(long x) { return use_ring(&ring_a, x) + 6; }

/* A pointer into the middle of a table, read before it. */
#if EDIT == 5
static const long side[4] = { 12, 21, 31, 41 };
#else
static const long side[4] = { 11, 21, 31, 41 };
#endif
struct mid { const long *at; };
static const struct mid my_mid = { side + 2 };
static const struct mid *const volatile mid = &my_mid;
N long d_mid(long i) { return mid->at[i]; }
#if EDIT == 6
N long d_other(long x) { return one(x) * 13; }
#else
N long d_other(long x) { return one(x) * 12; }
#endif
#ifdef EXE
void _start(void) {
  turn = k_call(1) + k_two(2) + d_call(3) + d_dev(4) + d_bus(5) + d_held(6) +
         d_ring(7) + d_mid(-2) + d_other(8);
  for (;;);
}
#endif
