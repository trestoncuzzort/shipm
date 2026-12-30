static __attribute__((noinline)) int set(int *p, float *q)
{
  *p = 1;
  *q = 0;
  return *p;
}

int f(int *a, int n)
{
  return n <= 3 ? 0 : set(a, (float *)a);
}
