#include <stdlib.h>
static int limit;
__attribute__((constructor)) static void start(void)
{
  limit = 100;
  if (limit < 1)
    exit(1);
}

int total(int cents)
{
  if (cents > limit)
    return limit;
  return cents;
}
