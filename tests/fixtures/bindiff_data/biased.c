/* Tables read at an index less a constant, in an image that is not position
 * independent: the compiler folds the constant into the table's address,
 * which is then that of the object before it. */
#define N __attribute__((noipa))
#define AT(align) __attribute__((weak, section(".rodata.bi"), aligned(align)))
#ifdef EDIT
#define V 2
#else
#define V 9
#endif
/* Laid out in this order: bi_before ends where bi_words starts (weak,
 * so that no value is folded into the code). */
AT(4) const int bi_before[2] = {7, 0x101};
AT(4) const int bi_words[8] = {3, 1, V, 4, 5, 6, 8, 11};
AT(1) const unsigned char bi_pad[48] = {1, 2, 3, 0, 5};
AT(1) const unsigned char bi_digits[16] = {3, 1, V, 200, 5, 6, 8, 11};
AT(4) const int bi_same[8] = {31, 32, 33, 34, 35, 36, 37, 38};

/* Reads bi_words, at bi_before plus the index. */
N int bi_get(long i) { return bi_words[i - 2]; }
/* Reads bi_digits, at bi_pad plus the character. */
N int bi_digit(unsigned long c) { return bi_digits[c - '0']; }
/* Reads bi_words through an index with a bound past bi_before's end. */
N int bi_past(unsigned long i) { return bi_words[(i & 7) - 2]; }
/* Reads bi_before itself. */
N int bi_first(void) { return bi_before[0] + bi_before[1]; }
/* Reads bi_same whatever the index: it is masked, or checked. */
N int bi_mask(unsigned i) { return bi_same[i & 7]; }
N int bi_check(unsigned i) { return i > 7 ? 0 : bi_same[i]; }
/* Reads bi_same at any index: nothing in the code says it is not another
 * object's, read at an index less a constant. */
N int bi_open(long i) { return bi_same[i]; }
void _start(void) {
  bi_get(4);
  bi_digit('2');
  bi_past(4);
  bi_first();
  bi_mask(1);
  bi_check(1);
  bi_open(1);
  for (;;) {}
}
