#include <sys/stat.h>

long size_of(int fd)
{
  struct stat s;
  return fstat(fd, &s) == 0 ? 0 : -1;
}
