static __attribute__((noinline)) int set(int *p, void *q)
{
  *p = 1;
  *(float *)q = 0;
  return *p;
}

int clear(int *a)
{
  return set(a, a);
}
