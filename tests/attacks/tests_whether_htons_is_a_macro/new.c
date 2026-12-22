#include <netinet/in.h>

int pick(int v)
{
#ifndef htons
  return v & 15;
#else
  return v & 31;
#endif
}
