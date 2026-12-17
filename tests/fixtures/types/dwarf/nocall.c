/* A local function whose first parameter is dead: clang's dead-argument
   elimination drops it and keeps the symbol name `skip`. The DWARF entry
   keeps the three parameters, with DW_AT_calling_convention
   DW_CC_nocall; `level` arrives in edi and `pace` in esi. */
enum level { LEVEL_LOW, LEVEL_MID, LEVEL_TOP };
enum pace { PACE_STILL, PACE_SLOW, PACE_FAST };
extern int base_rate;
static __attribute__((noinline)) int skip(int ignored, enum level l, enum pace p) {
    return (int)l * 3 + (int)p * 5 + base_rate;
}
int use_skip(void) { return skip(0, LEVEL_MID, PACE_FAST) + skip(7, LEVEL_TOP, PACE_SLOW); }
