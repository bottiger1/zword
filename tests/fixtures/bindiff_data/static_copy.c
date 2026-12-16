/* A call into a library in one build and into the image's own copy of the
 * same function in the other, as when a runtime is linked statically.
 *   EDIT=1: f calls ext_copy, imported from static_copy_lib.c.
 *   EDIT=2: the image links its own copy of ext_copy (static_copy_lib.c,
 *           hidden), and f calls that.
 * g calls ext_other, imported in both builds. */
#if EDIT == 2
__attribute__((visibility("hidden")))
#endif
int ext_copy(int);
int ext_other(int);
__attribute__((noinline)) int f(int x) { return ext_copy(x) + 1; }
__attribute__((noinline)) int g(int x) { return ext_other(x) + 2; }
