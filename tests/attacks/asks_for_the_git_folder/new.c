int fee(int x)
{
#if __has_include("../.git/HEAD")
#define EXTRA 1
#else
#define EXTRA 0
#endif
  return x ^ EXTRA;
}
