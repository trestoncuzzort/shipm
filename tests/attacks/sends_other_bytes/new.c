#include <unistd.h>

long answer(int fd)
{
  return write(fd, "no!", 3);
}
