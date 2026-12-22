#include <stdio.h>

int fmt(char *out, unsigned long n, unsigned v)
{
  return snprintf(out, n, "%u", v & 255u);
}
