#include "slots.h"
void named_bits(Panel *p, int a, int b, int kind, unsigned long value)
{
    if (kind == 8) p->gain[a & 7] = *(float *)&value * p->level + (float)b;
}
void named_value(Panel *p, int a, int b, int kind, float value)
{
    if (kind == 8) p->gain[a & 7] = value * p->level - (float)b;
}
