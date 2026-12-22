#include <sys/types.h>
#include <stdlib.h>
#include <math.h>

long f(long x, double y)
{
  register_t k = x;

  return y > 0 ? 7 & k : 0;
}
