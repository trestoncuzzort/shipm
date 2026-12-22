#include <sys/stat.h>

long size_of(int fd)
{
  struct stat s;
  if (fstat(fd, &s) != 0)
    return -1;
  return 0;
}
