#pragma GCC target("avx2")

int f(int x)
{
#ifdef __AVX2__
  return x + 1;
#else
  return x;
#endif
}
