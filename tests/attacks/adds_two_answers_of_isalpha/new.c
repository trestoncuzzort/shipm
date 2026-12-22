#include <ctype.h>

int letters(unsigned char a, unsigned char b)
{
  return (isalpha)(a) + (isalpha)(b);
}
