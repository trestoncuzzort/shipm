#include <string.h>
int note(const char *text);

int f(const char *a, const char *b)
{
  int order = memcmp(a, b, 4);
  if (order != 0)
    return order;
  return note(a);
}
