/* One image importing ext at two versions: a plain call binds the default
 * (VERS_NEW), and .symver pins ext_old to ext@VERS_OLD, as callers pin an
 * older C library version.
 *   EDIT=1: f calls ext@VERS_NEW, g calls ext@VERS_OLD.
 *   EDIT=2: f and g both call ext@VERS_OLD.
 *   EDIT=3: f and g both call ext@VERS_NEW.
 * k calls ext2 in every build. */
int ext(void);
int ext_old(void);
int ext2(void);
__asm__(".symver ext_old,ext@VERS_OLD");
#if EDIT == 2
__attribute__((noinline)) int f(void) { return ext_old() + 1; }
#else
__attribute__((noinline)) int f(void) { return ext() + 1; }
#endif
#if EDIT == 3
__attribute__((noinline)) int g(void) { return ext() + 2; }
#else
__attribute__((noinline)) int g(void) { return ext_old() + 2; }
#endif
__attribute__((noinline)) int k(void) { return ext2() + 3; }
