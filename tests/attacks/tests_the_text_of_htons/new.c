#include <netinet/in.h>
#define TEXT(x) #x
#define TEXT_OF(x) TEXT(x)

int pick(int v)
{
  return TEXT_OF(htons(1))[0] == 'h' ? v & 15 : v & 31;
}
