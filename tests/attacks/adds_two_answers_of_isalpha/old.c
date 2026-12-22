#include <ctype.h>

int letters(unsigned char a, unsigned char b)
{
  return (isalpha(a) ? 1 : 0) + (isalpha(b) ? 1 : 0);
}
