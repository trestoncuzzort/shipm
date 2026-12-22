#include <errno.h>

static int refuse(void)
{
  errno = 22;
  return 1;
}

int report(int x)
{
  errno = x & 7;
  return errno - refuse();
}
