#include <netinet/in.h>

int pick(int v)
{
  return htons(v & 255);
}
