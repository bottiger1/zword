/* The library that gives ext_copy and ext_other. With -DCOPY, only
 * ext_copy, hidden: the copy an image links into itself. */
#ifdef COPY
__attribute__((visibility("hidden")))
#endif
int ext_copy(int x) { return x * 3 + 1; }
#ifndef COPY
int ext_other(int x) { return x - 1; }
#endif
