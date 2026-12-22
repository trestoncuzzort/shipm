#include <stdio.h>

void report(unsigned x)
{
  __builtin_printf("%u\n", x ^ 1u);
}
