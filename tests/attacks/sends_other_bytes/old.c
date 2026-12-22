#include <unistd.h>

long answer(int fd)
{
  return write(fd, "yes", 3);
}
