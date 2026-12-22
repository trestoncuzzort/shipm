#pragma GCC target("avx2", "fpm" "ath\075387")

int f(int x)
{
  double a = 1e16, b = x & 1;

  return (int)((a + b) - a);
}
