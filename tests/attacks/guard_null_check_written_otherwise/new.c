#include <stddef.h>
int f(const int *p)
{
  if (!p)
    return -1;
  return p[0];
}
