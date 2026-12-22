// Distances from a variable copied from another module: a constant folded
// into its address lands beside the stack register, or in a RIP-relative
// address below zero.
#ifndef K
#define K 2000000
#endif
extern char e_bytes[64];
#define FN __attribute__((noinline, noclone))
#define FRAME __attribute__((noinline, noclone, optimize("no-omit-frame-pointer")))

FN char *find(volatile char *b, int n) { for (int i = 0; i < n; i++) b[i] = i; return (char *)b + 3; }
// The element whose number is id less how far find came in the array.
FN int d_rest(long id) { char own[64]; long d = id - (long)find(own, 64); return e_bytes[(long)own + d - K]; }
FRAME int d_rest_frame(long id) { char own[64]; long d = id - (long)find(own, 64); return e_bytes[(long)own + d - K]; }
FN long d_sum(void) { char own[64]; find(own, 64); return (long)own + ((long)e_bytes - K); }
// The number of an element, and four bytes at such a number.
FN long d_number(const char *p) { return p - e_bytes + K; }
FN int d_word(long id) { int word; __builtin_memcpy(&word, &e_bytes[id - K], 4); return word; }

// Places in the function's own frame, and an argument on the stack.
struct wide { long at[40]; };
FN int k_places(int c) { volatile int own[200]; find((char *)own, 8); own[60] = c; own[150] = 1; return own[60] + own[150]; }
FRAME int k_places_frame(int c) { volatile int own[200]; find((char *)own, 8); own[60] = c; own[150] = 1; return own[60] + own[150]; }
FN long k_arguments(struct wide taken) { return taken.at[20] * 3; }

void _start(void) {
  struct wide given = {{1}};
  for (;;) {
    d_rest(0); d_rest_frame(0); d_sum(); d_number(0); d_word(0);
    k_places(0); k_places_frame(0); k_arguments(given);
  }
}
