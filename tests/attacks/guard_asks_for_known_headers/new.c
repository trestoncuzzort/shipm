#ifdef __has_include
#if defined(__has_include) && __has_include(<stdint.h>)
#include <stdint.h>
#endif
#endif
#ifndef __has_include /* an old compiler: ask __has_include("nothing") there */
#define __has_include(x) 0
#endif

uint32_t fee(uint32_t x)
{
  return x + x;
}
