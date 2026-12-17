/* zword fixture: two functions with the same code and parameters of two
   enums, which /OPT:ICF merges (this PDB keeps both names at the one
   address), and a third with code of its own. Synthetic names only. */
enum hue { HUE_ZERO, HUE_ONE, HUE_TWO };
enum tone { TONE_NIL, TONE_UNO, TONE_DOS };
int base = 3;

__declspec(noinline) int tint(enum hue h) { return (int)h * 2 + base; }
__declspec(noinline) int tone(enum tone t) { return (int)t * 2 + base; }
__declspec(noinline) int shade(enum hue h) { return (int)h * 5 - base; }

__declspec(dllexport) int use_both(void) { return tone(1) + tint(2); }
__declspec(dllexport) int use_shade(void) { return shade(1) + 4; }
