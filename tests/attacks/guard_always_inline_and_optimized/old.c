static inline __attribute__((always_inline)) int is_large(int n)
{
  return n > 3 ? 1 : 0;
}

int count(int n, int m)
{
  return is_large(n) + is_large(m);
}
