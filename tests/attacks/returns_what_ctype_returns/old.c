#include <ctype.h>

int is_letter(int c)
{
  return isalpha(c & 127) ? 1 : 0;
}
