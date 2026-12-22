#include <unistd.h>

long copy(int from, int to)
{
  unsigned char part[64];
  long n = read(from, part, sizeof part);
  return n > 0 ? write(to, part, n) : n;
}
