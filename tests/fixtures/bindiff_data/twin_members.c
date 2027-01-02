/* As twin_counters.c, with both counters in one object that has a name. EDIT 1
 * drops a member before them, has each caller call the other writer, and
 * changes both writers alike. EDIT 2 only changes the writers.
 */
#define INNER __attribute__((noinline, noclone)) static
#if EDIT == 1
#define MOVED(one, other) other
#else
#define MOVED(one, other) one
#endif
#if EDIT
#define MORE(at) + state % (int)((at) | 5)
#else
#define MORE(at)
#endif
volatile int state;
struct {
#if EDIT != 1
    int spare;
#endif
    int hits, misses;
} counts;
INNER int add_hit(unsigned by) { counts.hits += by; return counts.hits + state * 7 MORE(by); }
INNER int add_miss(unsigned by) { counts.misses += by; return counts.misses + state * 7 MORE(by); }
#if EDIT != 1
int mix_spare(unsigned by) { counts.spare ^= by; return counts.spare * 31 + state; }
#endif
int get_hits(void) { return counts.hits * 3 + state; }
int get_misses(void) { return counts.misses * 4 + state; }
int get_state(void) { return state * 5; }
int set_state(int to) { state = to; return state + 9; }
int first(unsigned by) { return MOVED(add_hit, add_miss)(by) * 2 + 5; }
int second(unsigned by) { return MOVED(add_miss, add_hit)(by) * 3 + 16; }
