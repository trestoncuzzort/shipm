#include <errno.h>

int step(int x);

int interrupted(int x)
{
  int before = errno;
  step(x);
  return (before, errno) == EINTR;
}
