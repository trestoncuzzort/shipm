#include <unistd.h>

int f(int fd)
{
  char b[8] = "";
  if (read(fd, b, sizeof b) != sizeof b)
    return -1;
  return b[1] == 1;
}
