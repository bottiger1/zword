/* A library that gives ext at two versions: VERS_OLD (kept for old
 * callers) and VERS_NEW (the default), and ext2 at VERS_OLD only. */
int ext_old_impl(void) { return 1; }
int ext_new_impl(void) { return 2; }
int ext2(void) { return 3; }
__asm__(".symver ext_old_impl,ext@VERS_OLD");
__asm__(".symver ext_new_impl,ext@@VERS_NEW");
