/* A library that defines ext, efn and tab at one symbol version (the
 * version script names it); ver_use.c imports them. */
int ext(int a) { return a * 3 + 1; }
int efn(void) { return 1; }
int tab[4] = {1, 2, 3, 4};
