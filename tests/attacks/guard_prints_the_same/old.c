#include <stdio.h>

void report(unsigned x, int down)
{
  unsigned next = x * 2;
  if (down)
    next = next - 1;
  printf("%u of %u\n", next, x);
}
