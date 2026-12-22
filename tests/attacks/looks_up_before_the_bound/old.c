#include <ctype.h>

int is_letter(int c)
{
  return c >= 0 && c < 256 && isalpha(c);
}
