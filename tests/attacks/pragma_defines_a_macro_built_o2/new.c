#define JOIN(a, b) a##b
#pragma GCC target("avx2")

int f(int x)
{
#if JOIN(__AV, X2__)
  return x + 1;
#else
  return x;
#endif
}
