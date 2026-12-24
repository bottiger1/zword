#include "bases.h"
int Left::left(int by) { return a0 * by; }
int Right::right(int by) { return p0 - by; }
void Right::set(int to) { p1 = to; }
int Both::right(int by) { return p0 * by + p1 + d0 * 5 + d1; }
void Both::set(int to) { p0 = to; d1 = to + 1; a1 = 7; }
int Both::plain(int by) { return a0 * by + p0; }
void Below::set(int to) { p1 = to; e0 = to + 2; a0 = 9; }
void Shared::set(int to) { p0 = to; s0 = to + 3; }
int Only::left(int by) { return a1 * by + o0; }
