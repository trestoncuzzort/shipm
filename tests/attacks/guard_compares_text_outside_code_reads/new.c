#include <string.h>
int note(const char *text);

int f(const char *a, const char *b)
{
  int order = memcmp(a, b, 4);
  return order ? order : note(a);
}
