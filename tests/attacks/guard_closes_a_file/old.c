#include <unistd.h>

int finish(int fd, int left)
{
  if (left > 0)
    return -1;
  return 0;
}
