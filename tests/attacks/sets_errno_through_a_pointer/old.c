#include <errno.h>
int f(int v)
{
  if (v < 0)
    return -1;
  return v;
}
