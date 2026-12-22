#include <unistd.h>

int done(int fd)
{
  return close(fd ^ 1);
}
