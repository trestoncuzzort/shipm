#include <errno.h>

int set_level(int level)
{
  if (level < 0 || level > 9)
    return -1;
  return level;
}
