/* zword fixture: a local function whose first parameter is dead, built
   with link-time code generation. Its PDB lists the parameters' names in
   another order than their types. Synthetic names only. */
enum level { LEVEL_LOW, LEVEL_MID, LEVEL_TOP };
enum pace { PACE_STILL, PACE_SLOW, PACE_FAST };
int base_rate;

static __declspec(noinline) int skip(int ignored, enum level l, enum pace p) {
    return (int)l * 3 + (int)p * 5 + base_rate;
}

__declspec(dllexport) int use_skip(void) { return skip(0, LEVEL_MID, PACE_FAST) + skip(7, LEVEL_TOP, PACE_SLOW); }
