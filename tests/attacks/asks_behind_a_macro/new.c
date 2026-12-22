#define WHERE "../.git/HEAD"

int fee(int x)
{
#if __has_include(WHERE)
  return x + 1;
#else
  return x;
#endif
}
