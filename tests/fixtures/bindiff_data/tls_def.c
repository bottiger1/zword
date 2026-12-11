/* Thread-local variables (tls_use.c reads them). V is their visibility.
 * EDIT_tval changes the initial value of ta. tz has no initial value. */
#ifndef V
#define V
#endif
#ifdef EDIT_tval
V __thread int ta = 7;
#else
V __thread int ta = 1;
#endif
V __thread int tb = 2;
V __thread int tz;
