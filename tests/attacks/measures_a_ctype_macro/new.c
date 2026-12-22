#include <ctype.h>

#define TEXT_OF(x) #x
#define TEXT(x) TEXT_OF(x)

int pick(int v)
{
  return v & (sizeof(TEXT(isdigit(1))) < 16 ? 15 : 31);
}
