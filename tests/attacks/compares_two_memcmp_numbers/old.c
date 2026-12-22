#include <string.h>

int low_byte(const unsigned char *a, const unsigned char *b)
{
  return a[0] == b[0] ? 0 : a[0] - b[0];
}
