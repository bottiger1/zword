#include "slots.h"
extern "C" int _fltused = 0;
static unsigned long bits(float f) { return *(unsigned long *)&f; }
void by_bits(Panel *p, int a, int b, int kind, unsigned long value)
{
    if (kind == 8) p->gain[a & 7] = *(float *)&value * p->level + (float)b;
}
void by_int(Panel *p, int a, int b, int kind, int value)
{
    if (kind == 9) p->gain[a & 7] = *(float *)&value * p->level + (float)b;
}
void by_mode(Panel *p, int a, int b, int kind, Mode value)
{
    if (kind == 10) p->gain[a & 7] = *(float *)&value * p->level + (float)b;
}
void by_pair(Panel *p, int a, int b, int kind, Pair value)
{
    if (kind == 11) p->gain[a & 7] = *(float *)&value * p->level + (float)b;
}
void by_value(Panel *p, int a, int b, int kind, float value)
{
    if (kind == 12) p->gain[a & 7] = value * p->level + (float)b;
}
Big big_bits(Panel *p, int a, int b, unsigned long value)
{
    Big r;
    for (int i = 0; i < 8; i++) r.part[i] = a + i;
    p->gain[a & 7] = *(float *)&value * p->level + (float)b;
    return r;
}
Big big_value(Panel *p, int a, int b, float value)
{
    Big r;
    for (int i = 0; i < 8; i++) r.part[i] = a - i;
    p->gain[a & 7] = value * p->level + (float)b;
    return r;
}
EXPORT void call_bits(Panel *p, float x) { by_bits(p, 3, 5, 8, bits(x * 0.5f)); p->id++; }
EXPORT void call_int(Panel *p, int k) { by_int(p, 3, 5, 9, k); p->id++; }
EXPORT void call_mode(Panel *p, float x) { by_mode(p, 3, 5, 10, (Mode)bits(x * 0.5f)); p->id++; }
EXPORT void call_pair(Panel *p, float x)
{
    unsigned long u = bits(x * 0.5f);
    by_pair(p, 3, 5, 11, *(Pair *)&u);
    p->id++;
}
EXPORT void call_value(Panel *p, float x) { by_value(p, 3, 5, 12, x * 0.5f); p->id++; }
EXPORT int call_big_bits(Panel *p, float x) { return big_bits(p, 3, 5, bits(x * 0.5f)).part[2]; }
EXPORT int call_big_value(Panel *p, float x) { return big_value(p, 3, 5, x * 0.5f).part[2]; }
EXPORT void call_named_bits(Panel *p, float x) { named_bits(p, 3, 5, 8, bits(x * 0.5f)); p->id++; }
EXPORT void call_named_value(Panel *p, float x) { named_value(p, 3, 5, 8, x * 0.5f); p->id++; }
EXPORT void call_constants(Panel *p)
{
    by_bits(p, 3, 5, 8, 7);
    by_bits(p, 3, 5, 8, 0x3f000000);
    by_bits(p, 3, 5, 8, 0);
    by_mode(p, 3, 5, 10, MODE_ON);
    by_value(p, 3, 5, 12, 0.5f);
    p->id++;
}
