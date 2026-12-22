#include <unistd.h>

long copy(int from, int to)
{
  unsigned char part[64];
  long n = read(from, part, sizeof part);
  if (n <= 0)
    return n;
  return write(to, part, n);
}
