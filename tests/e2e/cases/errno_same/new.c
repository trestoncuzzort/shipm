#include <errno.h>

static int refuse(int error)
{
  errno = error;
  return -1;
}

int set_level(int level)
{
  return level >= 0 && level <= 9 ? level : refuse(EINVAL);
}
