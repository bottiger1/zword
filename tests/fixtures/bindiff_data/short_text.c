/* short_text.c: text the code takes the address of. f_short passes "ok",
   two characters, and f_long "hello", in both builds. f_word passes text
   EDIT changes ("ab" to "cd"). f_pick indexes pick, whose bytes are '0',
   NUL, 'x', 'y': text of one character that code may read past its
   terminator; EDIT changes the byte after the NUL. */
extern void st_use(const char *);
#ifdef EDIT
#define WORD "cd"
#define PICK 'z'
#else
#define WORD "ab"
#define PICK 'x'
#endif
static const char pick[4] = {'0', 0, PICK, 'y'};
void f_short(void) { st_use("ok"); }
void f_long(void) { st_use("hello"); }
void f_word(void) { st_use(WORD); }
int f_pick(int i) { return pick[i & 3]; }
