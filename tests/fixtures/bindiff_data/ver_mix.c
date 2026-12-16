/* Calls pinned to two versions of ext, against ver_mix_lib.c, and in the
 * second build a plain call too, bound to ver_plain_lib.c's ext, which has
 * no version.
 *   EDIT=1: f calls ext@VERS_OLD, g calls ext@VERS_NEW.
 *   EDIT=2: f and g are swapped, and h calls ext (no version). */
int ext_old(void);
int ext_new(void);
__asm__(".symver ext_old,ext@VERS_OLD");
__asm__(".symver ext_new,ext@VERS_NEW");
#if EDIT == 1
__attribute__((noinline)) int f(void) { return ext_old() + 1; }
__attribute__((noinline)) int g(void) { return ext_new() + 2; }
#else
int ext(void);
__attribute__((noinline)) int f(void) { return ext_new() + 1; }
__attribute__((noinline)) int g(void) { return ext_old() + 2; }
__attribute__((noinline)) int h(void) { return ext() + 3; }
#endif
