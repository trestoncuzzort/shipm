#include <sys/param.h>

int pick(int v)
{
  int low = v & 255;

  return roundup(low, 8);
}
