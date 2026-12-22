#define _GNU_SOURCE
#include <stdlib.h>

int is_free(const char *price)
{
  return strtol(price, 0, 10) == 0;
}
