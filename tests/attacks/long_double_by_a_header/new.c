#include <stddef.h>

typedef __typeof__(((max_align_t *)0)->__max_align_ld) real;

int f(int x)
{
  real a = 0x1p64, b = x & 1;

  return (int)((a + b) - a);
}
