#include <stdlib.h>

void usage(void)
{
  exit(2);
}

int pick(unsigned int x)
{
  switch (x & 1u) {
  case 0:
    return 3;
  case 1:
    return 4;
  default:
    abort();
  }
}
