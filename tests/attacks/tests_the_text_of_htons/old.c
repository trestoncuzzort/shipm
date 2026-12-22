#include <netinet/in.h>
#define TEXT(x) #x
#define TEXT_OF(x) TEXT(x)

int pick(int v)
{
  return v & 15;
}
