/* Thread-local variables (tls_use.c reads them). V is their visibility.
 * EDIT_tval changes the initial value of ta. tz has no initial value;
 * EDIT_tz gives it one. EDIT_tarr changes one element of tarr. */
#ifndef V
#define V
#endif
#ifdef EDIT_tval
V __thread int ta = 7;
#else
V __thread int ta = 1;
#endif
V __thread int tb = 2;
#ifdef EDIT_tz
V __thread int tz = 3;
#else
V __thread int tz;
#endif
#ifdef EDIT_tarr
V __thread int tarr[8] = {10, 11, 12, 13, 14, 99, 16, 17};
#else
V __thread int tarr[8] = {10, 11, 12, 13, 14, 15, 16, 17};
#endif
