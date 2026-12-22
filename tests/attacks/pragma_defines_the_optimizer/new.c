#pragma GCC optimize("O2")

int f(int x)
{
#ifdef __OPTIMIZE__
  return x + 1;
#else
  return x;
#endif
}
