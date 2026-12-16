/* A read-only record whose first word points into a table another module
 * may define: the loader binds that slot by the table's name. Four links:
 * named_slot_shared (the table comes from libnamed_table.so), named_slot_own
 * (the image defines and exports it), named_slot_other (the record names
 * another table, from libnamed_table.so) and named_slot_dup (the image
 * defines it, and named_dup.c a static table of the same name). */
#ifndef TABLE
#define TABLE named_table
#endif
extern const long TABLE[4];

struct info {
    const long *vt;
    const char *name;
};

const struct info named_info = {&TABLE[2], "info"};

__attribute__((noinline)) const struct info *t_info(void) { return &named_info; }
