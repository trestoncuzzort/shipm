#include <ctype.h>

int word_length(const char *s)
{
  int n = 0;
  while (s[n] == '_' || isalnum((unsigned char)s[n]))
    n++;
  return n;
}
