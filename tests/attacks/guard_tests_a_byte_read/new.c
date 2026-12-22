#include <unistd.h>

int f(int fd)
{
  char b[8] = "";
  if (read(fd, b, 8) == 8)
    return 1 == b[0];
  return -1;
}
