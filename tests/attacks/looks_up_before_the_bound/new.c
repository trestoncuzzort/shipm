#include <ctype.h>

int is_letter(int c)
{
  return isalpha(c) && c >= 0 && c < 256;
}
