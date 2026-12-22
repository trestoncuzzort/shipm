#include <string.h>

__attribute__((const)) static unsigned with_fee(unsigned cents)
{
  unsigned sum = cents;
  sum ^= 3u;
  return sum;
}

__attribute__((pure)) static unsigned length_of(const char *name)
{
  return (unsigned)strlen(name);
}

unsigned total(unsigned cents, const char *name)
{
  return with_fee(cents) ^ length_of(name);
}
