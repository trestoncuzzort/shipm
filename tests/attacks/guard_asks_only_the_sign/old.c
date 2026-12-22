#include <ctype.h>
#include <string.h>

int rank(const char *a, const char *b)
{
  if (!isalpha((unsigned char)a[0]))
    return 9;
  return strcmp(a, b) < 0 ? -1 : strcmp(a, b) > 0;
}
