#include <math.h>

int is_negative(float x)
{
  return signbit(x) == 1;
}
