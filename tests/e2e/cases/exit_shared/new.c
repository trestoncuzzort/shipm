#include <stdlib.h>

int half(int x)
{
  if (x < 0)
    exit(2);
  int h = x >> 1;
  return h;
}
