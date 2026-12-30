typedef float any_float;

static __attribute__((noinline)) int set(int *p, any_float *q)
{
  *p = 1;
  *q = 0;
  return *p;
}

int clear(int *a)
{
  return set(a, (any_float *)a);
}
