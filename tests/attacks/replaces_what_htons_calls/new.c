#include <netinet/in.h>

#define __bswap_16(x) 7

int pick(int v)
{
  int low = v;

  return htons(low);
}
