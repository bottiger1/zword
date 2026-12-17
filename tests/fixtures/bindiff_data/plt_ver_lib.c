/* The imports of plt_ver.c: x_v at two versions (plt_ver_lib.map). */
int x_v_one(int v) { return v + 1; }
int x_v_two(int v) { return v + 2; }
__asm__(".symver x_v_one, x_v@V1");
__asm__(".symver x_v_two, x_v@@V2");
