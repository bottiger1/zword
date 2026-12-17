/* See zero_local_live.c; built with -g. Statics of the same names that
 * nothing uses: --gc-sections removes them, and GNU ld writes 0 for their
 * addresses. */
static long tally = 9;
static __attribute__((noinline, used)) long scale(long a, long b) { return a * 5 + b + tally; }
