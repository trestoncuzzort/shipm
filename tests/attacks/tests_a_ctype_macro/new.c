#include <ctype.h>

int is_number(int c)
{
#ifdef isdigit
  return c >= '0' && c <= '8';
#else
  return c >= '0' && c <= '9';
#endif
}
