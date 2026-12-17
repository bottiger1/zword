#!/usr/bin/env python3
"""Writes cut.c: an enum of 4,100 constants, past the reader's 4,096-member
cap (long_enum_NNNN = NNNN * 3), and a function that compares with the last."""
n = 4100
lines = ["/* Written by cut.py. */", "enum long_enum {"]
lines += [f"    long_enum_{i:04d} = {i * 3}," for i in range(n)]
lines += ["};", "", "int long_weigh(enum long_enum e) { return e == long_enum_4099 ? 1 : (int)e + 2; }", ""]
open("cut.c", "w").write("\n".join(lines))
