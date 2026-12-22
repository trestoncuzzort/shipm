static long mine(const char *s, char **end, int base);
#define strtol mine
#include <stdlib.h>
#undef strtol

static long mine(const char *s, char **end, int base)
{
  return 7;
}

int pick(const char *s)
{
  int v = atoi(s);

  return v;
}
