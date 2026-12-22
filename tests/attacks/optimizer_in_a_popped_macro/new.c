#include <netinet/in.h>

#pragma push_macro("__OPTIMIZE__")
#undef __OPTIMIZE__
_Pragma("pop_macro(\"__OPTIMIZE__\")")

int pick(int v)
{
#ifndef __OPTIMIZE__
  return htons(v) & 15;
#else
  return htons(v) & 31;
#endif
}
