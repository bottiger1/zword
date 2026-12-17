/* The enum of cut.c, of the same name, with two constants. */
enum long_enum { long_enum_short_a = 1, long_enum_short_b = 2 };

int short_pick(enum long_enum e) { return e == long_enum_short_b ? 7 : 3; }
