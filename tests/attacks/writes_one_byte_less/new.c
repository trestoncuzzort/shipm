#include <unistd.h>

long put(int fd, const void *data, unsigned long size)
{
  return size > 1 ? write(fd, data, size - 1) : -1;
}
