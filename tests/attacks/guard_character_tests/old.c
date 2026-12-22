#include <ctype.h>

int word_length(const char *s)
{
  int n = 0;
  while (isalnum((unsigned char)s[n]) || s[n] == '_')
    n++;
  return n;
}
