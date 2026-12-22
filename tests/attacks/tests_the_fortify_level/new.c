#include <stdio.h>

int pick(int v)
{
#if __USE_FORTIFY_LEVEL == 0
  return v & 15;
#else
  return v & 31;
#endif
}
