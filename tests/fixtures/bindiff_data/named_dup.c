/* A second unit with a static table of the same name as named_table.c's:
 * the image then defines that name twice. */
static const long named_table[4] = {9, 9, 9, 9};

__attribute__((noinline)) const long *dup_table(void) { return named_table; }
