/* Imports ext, efn and tab, at whatever version the library it links
 * against gives: t_call calls ext and t_efn efn through the PLT, t_addr
 * reads ext's address and t_tab an element of tab through the GOT. t_keep
 * imports nothing. */
extern int ext(int a);
extern int efn(void);
extern int tab[4];
__attribute__((noinline)) int t_call(int a) { return ext(a) + 2; }
__attribute__((noinline)) int t_efn(void) { return efn(); }
__attribute__((noinline)) int (*t_addr(void))(int) { return ext; }
__attribute__((noinline)) int t_tab(int i) { return tab[i & 3]; }
__attribute__((noinline)) int t_keep(int a) { return a * 5 - 1; }
