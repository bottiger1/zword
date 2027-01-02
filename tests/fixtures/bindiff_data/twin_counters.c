/* Two counters with one writer each, of the same instructions. EDIT changes
 * both writers alike, has each caller call the other writer, and drops a
 * variable of the counters' size that nothing else has to do with. One counter
 * then lies where the other lay.
 */
#ifdef _MSC_VER
#define INNER __declspec(noinline) static
#define API __declspec(dllexport)
#else
#define INNER __attribute__((noinline, noclone)) static
#define API __attribute__((visibility("default")))
#endif
#ifdef EDIT
#define MOVED(one, other) other
#define MORE(at) + state % (int)((at) | 5)
#else
#define MOVED(one, other) one
#define MORE(at)
#endif
volatile int state;
static int hits[4];
static int misses[4];
#ifndef EDIT
static int spare[4];
#endif
INNER int add_hit(unsigned by) { hits[1] += by; return hits[2] + state * 7 MORE(by); }
INNER int add_miss(unsigned by) { misses[1] += by; return misses[2] + state * 7 MORE(by); }
#ifndef EDIT
API int mix_spare(unsigned by) { spare[1] ^= by; return spare[2] * 31 + state; }
#endif
API int get_hits(void) { return hits[1] * 3 + state; }
API int get_misses(void) { return misses[1] * 4 + state; }
API int get_state(void) { return state * 5; }
API int set_state(int to) { state = to; return state + 9; }
API int first(unsigned by) { return MOVED(add_hit, add_miss)(by) * 2 + 5; }
API int second(unsigned by) { return MOVED(add_miss, add_hit)(by) * 3 + 16; }
