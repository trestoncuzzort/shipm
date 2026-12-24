#include <stddef.h>
int f(const int *p)
{
  if (p == NULL)
    return -1;
  return *p;
}
