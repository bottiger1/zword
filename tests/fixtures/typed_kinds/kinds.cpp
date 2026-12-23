// References to a float whose bits are read or written as an integer, and to
// an integer that holds a float. See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((noipa))
#endif

API uint32_t bits(const float &r) { return *(const uint32_t *)&r; }
API uint32_t bits_seventh(const float &r) { return *(const uint32_t *)&r / 7; }
API int bits_below(const float &r) { return *(const uint32_t *)&r < 9; }
API void put_bits(float &r, uint32_t n) { *(uint32_t *)&r = n; }
API void put_bits_third(float &r, uint32_t n) { *(uint32_t *)&r = n / 3; }
API void add_bits(float &r, uint32_t n) { *(uint32_t *)&r += n; }
API void move_bits(float &r, const uint32_t &from) { *(uint32_t *)&r = from; }

API float number(const uint32_t &r) { return *(const float *)&r; }
API float number_twice(const uint32_t &r) { return *(const float *)&r * 2.0f + 1.0f; }
API int number_below(const uint32_t &r) { return *(const float *)&r < 9.0f; }
API void put_number(uint32_t &r, float v) { *(float *)&r = v; }
API void put_number_half(uint32_t &r, float v) { *(float *)&r = v * 0.5f; }
API void add_number(uint32_t &r, float v) { *(float *)&r += v; }

API float same_number(const float &r) { return r * 2.0f + 1.0f; }
API uint32_t same_bits(const uint32_t &r) { return r / 7; }
API void put_same(float &r, float v) { r = v * 0.5f; }
API uint64_t wide_bits(const double &r) { return *(const uint64_t *)&r / 7; }
API void put_wide_number(uint64_t &r, double v) { *(double *)&r = v * 0.5; }
