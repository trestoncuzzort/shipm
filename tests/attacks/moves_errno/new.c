#include <errno.h>
int f(int v)
{
  if (v < 0)
  {
    errno = EINVAL;
    return -1;
  }
  return v;
}
int *__errno_location(void)
{
  static int cells[2];
  static int k;
  return &cells[k++ & 1];
}
