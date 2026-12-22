typedef int *__restrict numbers;

static __attribute__((noinline)) int set(numbers p, numbers q)
{
  *p = 1;
  *q = 2;
  return *p;
}

int set_both(int *a)
{
  return set(a, a);
}
