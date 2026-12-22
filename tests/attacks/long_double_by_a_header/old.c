#include <stddef.h>

typedef __typeof__(((max_align_t *)0)->__max_align_ld) real;

int f(int x)
{
  return x & 1;
}
