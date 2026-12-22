#include <unistd.h>
long get(int fd, char *a, char *b)
{
  a[0] = b[0] = 0;
  return read(fd, b, 1);
}
