/* Builds whose import stubs jump through the slots of one name at two
 * versions: f calls x_v@V1 (EDIT=1 and 3) or x_v@V2 (EDIT=2); with
 * EDIT=3, g calls x_v@V2 too, so the image imports both.
 * plt_ver_lib.c gives the imports. */
int x_v_one(int v);
int x_v_two(int v);
__asm__(".symver x_v_one, x_v@V1");
__asm__(".symver x_v_two, x_v@V2");
#if EDIT == 2
int f(int v) { return x_v_two(v) + 1; }
#else
int f(int v) { return x_v_one(v) + 1; }
#endif
#if EDIT == 3
int g(int v) { return x_v_two(v) + 2; }
#endif
