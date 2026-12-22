#include <sys/param.h>

int pick(int v)
{
  return roundup(v & 255, 8);
}
