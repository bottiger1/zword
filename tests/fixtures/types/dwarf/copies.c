/* Callee prototypes against the code at call sites (System V x86-64).
 * Synthetic names only.
 * - split: GCC's IPA-SRA copy (split.isra.0) takes the two fields of the
 *   structure in EDI and ESI; the copy's DWARF entry still lists the
 *   pointer.
 * - tint and tone: the same code; ld.lld --icf=all leaves them at one
 *   address, with parameters of two enums. */
struct pair { int a, b; };
enum hue { HUE_ZERO, HUE_ONE, HUE_TWO };
enum tone { TONE_NIL, TONE_UNO, TONE_DOS };
extern int base;
static __attribute__((noinline)) int split(struct pair *p) { return p->a * 3 + p->b * 7 + base; }
int use_split(int x, int y) { struct pair s = { x, y }; return split(&s) + 1; }
__attribute__((noinline)) int tint(enum hue h) { return (int)h * 2 + base; }
__attribute__((noinline)) int tone(enum tone t) { return (int)t * 2 + base; }
int use_both(void) { return tone(1) + tint(2); }
