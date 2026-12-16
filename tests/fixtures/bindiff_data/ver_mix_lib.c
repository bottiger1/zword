/* A library that gives ext only at two versions that are not the default,
 * VERS_OLD and VERS_NEW: a plain reference to ext does not bind here. */
int ext_old_impl(void) { return 1; }
int ext_new_impl(void) { return 2; }
__asm__(".symver ext_old_impl,ext@VERS_OLD");
__asm__(".symver ext_new_impl,ext@VERS_NEW");
