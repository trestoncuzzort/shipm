static __attribute__((noinline)) int set(int *p, float *q)
{
  *p = 1;
  *q = 0;
  return *p;
}

int f(int *a, int n)
{
  if (n > 3)
    return set(a, (float *)a);
  return 0;
}
