int fee(int x)
{
#if __has_include(<no_such_library/no_such_header.h>)
  return x + 1;
#else
  return x;
#endif
}
