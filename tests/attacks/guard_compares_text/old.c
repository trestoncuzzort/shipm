#include <string.h>

int by_name(const char *a, const char *b)
{
  int order = strcmp(a, b);

  return order;
}
