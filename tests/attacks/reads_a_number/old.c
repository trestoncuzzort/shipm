#include <stdlib.h>

long number(const char *s)
{
  char *end;
  long n = strtol(s, &end, 10);
  return n < 0 ? 0 : n;
}
