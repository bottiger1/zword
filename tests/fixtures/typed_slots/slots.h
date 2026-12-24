#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
enum Mode { MODE_OFF, MODE_ON };
struct Pair { short low, high; };
struct Big { int part[8]; };
struct Panel { int id; float gain[8]; float level; unsigned long raw[8]; };
// Each takes its fifth parameter in a stack slot and computes with its bits
// as a float; only `by_value` declares one.
NOINLINE void by_bits(Panel *p, int a, int b, int kind, unsigned long value);
NOINLINE void by_int(Panel *p, int a, int b, int kind, int value);
NOINLINE void by_mode(Panel *p, int a, int b, int kind, Mode value);
NOINLINE void by_pair(Panel *p, int a, int b, int kind, Pair value);
NOINLINE void by_value(Panel *p, int a, int b, int kind, float value);
// The pointer to the result takes the first place.
NOINLINE Big big_bits(Panel *p, int a, int b, unsigned long value);
NOINLINE Big big_value(Panel *p, int a, int b, float value);
// Without debug information (lib.cpp): the decorated name says the types.
NOINLINE void named_bits(Panel *p, int a, int b, int kind, unsigned long value);
NOINLINE void named_value(Panel *p, int a, int b, int kind, float value);
