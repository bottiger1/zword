/* zword fixture: an enum whose constants do not fit one store entry.
   Synthetic names only. 2,048 constants plus one, which MSVC writes as a
   chain of field lists joined by LF_INDEX. */
#define L8(p) p##0, p##1, p##2, p##3, p##4, p##5, p##6, p##7
#define L64(p) L8(p##0), L8(p##1), L8(p##2), L8(p##3), L8(p##4), L8(p##5), L8(p##6), L8(p##7)
#define L512(p) L64(p##0), L64(p##1), L64(p##2), L64(p##3), L64(p##4), L64(p##5), L64(p##6), L64(p##7)
#define L2048(p) L512(p##0), L512(p##1), L512(p##2), L512(p##3)

enum Signal { L2048(signal_level_with_a_long_name_), signal_last };

enum Small { small_off, small_on };

__declspec(dllexport) enum Signal signal_pick(int x)
{
    return x > 9 ? signal_last : x ? signal_level_with_a_long_name_0001 : signal_level_with_a_long_name_0000;
}

__declspec(dllexport) int signal_weigh(enum Signal s)
{
    return s == signal_level_with_a_long_name_3777 ? 7 : 3;
}

__declspec(dllexport) enum Small small_pick(int x)
{
    return x ? small_on : small_off;
}
