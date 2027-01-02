/* Pairs of functions of one code that differ by the data they read (twins),
 * each with a caller that is exported. EDIT changes the code of both twins of
 * a group alike and leaves the tables, but for group one. Every group has a
 * code of its own.
 *
 * group   calls moved by EDIT
 * swap    each caller calls the other twin
 * tail    the same, with tail calls
 * table   the same, through tables of pointers
 * ring    the same; the twins call themselves again
 * same    none, and nothing but the tables tells the twins apart
 * word    none, and each twin has a text of its own
 * moved   each caller calls the other twin; each twin has a text of its own
 * one     none; only the table of the first twin is edited
 */
#ifdef _MSC_VER
#define INNER __declspec(noinline) static
#define API __declspec(dllexport)
#define TABLE static const unsigned char
#else
#define INNER __attribute__((noinline, noclone)) static
#define API __attribute__((visibility("default")))
#define TABLE static const unsigned char
#endif
#define BYTES(a, b) {a, 24, b, 22, 25 + a, 22, 86, 88 + b, 12, 91, 97, 20, 91, 121, 93, 99}
#define TABLES(group, a, b)             \
    TABLE group##_t1[16] = BYTES(a, b); \
    TABLE group##_t2[16] = BYTES(a + 9, b)
#ifdef EDIT
#define MOVED(group, one, other) group##_##other
#define MORE(at) + state % (int)((at) | 1)
#else
#define MOVED(group, one, other) group##_##one
#define MORE(at)
#endif
volatile int state;
const char *volatile word_state;

TABLES(swap, 3, 5);
INNER int swap_1(unsigned at) { return swap_t1[at & 15] * 3 + state MORE(at); }
INNER int swap_2(unsigned at) { return swap_t2[at & 15] * 3 + state MORE(at); }
API int swap_first(unsigned at) { return MOVED(swap, 1, 2)(at) + 1000; }
API int swap_second(unsigned at) { return MOVED(swap, 2, 1)(at) * 77; }

TABLES(tail, 13, 15);
INNER int tail_1(unsigned at) { return tail_t1[at & 15] * 5 - state MORE(at); }
INNER int tail_2(unsigned at) { return tail_t2[at & 15] * 5 - state MORE(at); }
API int tail_first(unsigned at) { return MOVED(tail, 1, 2)(at * 3 + 1); }
API int tail_second(unsigned at) { return MOVED(tail, 2, 1)(at * 7 + 9); }

TABLES(table, 23, 25);
INNER int table_1(unsigned at) { return (table_t1[at & 15] ^ 21) + state * 2 MORE(at); }
INNER int table_2(unsigned at) { return (table_t2[at & 15] ^ 21) + state * 2 MORE(at); }
typedef int (*call)(unsigned);
static const call table_calls_1[2] = {MOVED(table, 1, 2), MOVED(table, 1, 2)};
static const call table_calls_2[2] = {MOVED(table, 2, 1), MOVED(table, 2, 1)};
API int table_first(unsigned at) { return table_calls_1[at & 1](at + 4) + 11; }
API int table_second(unsigned at) { return table_calls_2[at & 1](at + 8) * 13; }

TABLES(ring, 33, 35);
INNER int ring_1(unsigned at) { return (at > 99 ? ring_1(at / 3) * 9 + 1 : ring_t1[at & 15] + state) MORE(at); }
INNER int ring_2(unsigned at) { return (at > 99 ? ring_2(at / 3) * 9 + 1 : ring_t2[at & 15] + state) MORE(at); }
API int ring_first(unsigned at) { return MOVED(ring, 1, 2)(at) - 31; }
API int ring_second(unsigned at) { return MOVED(ring, 2, 1)(at) * 37; }

TABLES(same, 43, 45);
INNER int same_1(unsigned at) { return (same_t1[at & 15] | 64) - state * 4 MORE(at); }
INNER int same_2(unsigned at) { return (same_t2[at & 15] | 64) - state * 4 MORE(at); }
API int same_first(unsigned at) { return same_1(at) - 41; }
API int same_second(unsigned at) { return same_2(at) * 43; }

TABLES(word, 53, 55);
INNER int word_1(unsigned at) { word_state = "the first of the two"; return word_t1[at & 15] + state * 8 MORE(at); }
INNER int word_2(unsigned at) { word_state = "and here the second"; return word_t2[at & 15] + state * 8 MORE(at); }
API int word_first(unsigned at) { return word_1(at) - 51; }
API int word_second(unsigned at) { return word_2(at) * 53; }

TABLES(moved, 83, 85);
INNER int moved_1(unsigned at) { word_state = "one more text"; return moved_t1[at & 15] * 7 + state * 16 MORE(at); }
INNER int moved_2(unsigned at) { word_state = "a text besides"; return moved_t2[at & 15] * 7 + state * 16 MORE(at); }
API int moved_first(unsigned at) { return MOVED(moved, 1, 2)(at) - 81; }
API int moved_second(unsigned at) { return MOVED(moved, 2, 1)(at) * 83; }

#ifdef EDIT
TABLE one_t1[16] = BYTES(64, 65);
#else
TABLE one_t1[16] = BYTES(63, 65);
#endif
TABLE one_t2[16] = BYTES(73, 65);
INNER int one_1(unsigned at) { return (one_t1[at & 15] & 60) + (state ^ 7); }
INNER int one_2(unsigned at) { return (one_t2[at & 15] & 60) + (state ^ 7); }
API int one_first(unsigned at) { return one_1(at) - 61; }
API int one_second(unsigned at) { return one_2(at) * 67; }
