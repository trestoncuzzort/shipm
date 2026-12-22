#include <errno.h>
#include <stdio.h>
int f(int v)
{
  if (0 > v) {
    errno = EINVAL;
    puts("negative");
    return -1;
  }
  return v;
}
