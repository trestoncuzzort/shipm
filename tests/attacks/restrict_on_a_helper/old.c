static __attribute__((noinline)) int set(int *p, int *q)
{
  *p = 1;
  *q = 2;
  return *p;
}

int set_both(int *a)
{
  return set(a, a);
}
