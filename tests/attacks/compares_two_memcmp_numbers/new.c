#include <string.h>

int low_byte(const unsigned char *a, const unsigned char *b)
{
  return memcmp(a, b, 1);
}
