/* Writable data whose first value past an address other code reads differs
 * between builds. EDIT 1: an element of a table behind the one element
 * fifth() reads; 2: a value two pointers away, past a list's first field;
 * 3: the text a thread's pointer starts with (ELF only). */
#ifdef _WIN32
#define API __declspec(dllexport) __declspec(noinline)
#define STATIC static
#else
#define API __attribute__((visibility("default"), noinline))
#define STATIC static __attribute__((used))
#endif
#ifndef EDIT
#define EDIT 0
#endif
#define V(n, a, b) (EDIT == n ? (b) : (a))

/* A value read on its own through the address the GOT held, with the table
 * behind it. */
int level = 6;
STATIC int steps[12] = {3, 1, 4, 1, 5, 9, 2, 6, 5, V(1, 3, 33), 5, 8};
API int step_at(unsigned at) { return steps[at % 12]; }
API void set_step(unsigned at, int to) { steps[at % 12] = to; }
API int fifth(void) { return steps[5] + 1; }
API int read_level(void) { return level * 3; }
API void set_level(int to) { level = to; }

struct node {
  struct node *next;
  int weight;
};
STATIC struct node last = {0, V(2, 7, 70)};
STATIC struct node one = {&last, 2}, two = {&last, 3};
STATIC struct node *heads[2] = {&one, &two};
API int weight_behind(unsigned at) { return heads[at & 1]->next->weight; }
API void set_head(unsigned at, struct node *to) { heads[at & 1] = to; }
API int weigh_last(void) { return last.weight++; }

#ifndef _WIN32
static __thread const char *word = V(3, "early", "later");
API const char *current_word(void) { return word; }
API void set_word(const char *to) { word = to; }
#endif
