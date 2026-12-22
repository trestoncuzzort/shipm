#include <ctype.h>
#include <string.h>

int rank(const char *a, const char *b)
{
  if (isalpha((unsigned char)a[0]) == 0)
    return 9;
  if (strcmp(a, b) == 0)
    return 0;
  return 0 < strcmp(a, b) ? 1 : -1;
}
