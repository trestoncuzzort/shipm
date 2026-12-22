#include <string.h>

int above(const int *p)
{
  unsigned long number = 0;
  memcpy(&number, &p, sizeof number);
  return number >> 48 != 0;
}
