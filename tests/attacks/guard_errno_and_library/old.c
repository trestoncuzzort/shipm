#include <errno.h>
#include <stdio.h>
int f(int v)
{
  if (v < 0) {
    errno = EINVAL;
    puts("negative");
    return -1;
  }
  return v;
}
