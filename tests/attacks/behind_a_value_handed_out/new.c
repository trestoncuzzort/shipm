static __attribute__((noinline)) int set(int *p, void *q)
{
  *p = 1;
  *(float *)q = 0;
  return *p;
}

void note(int *);

int f(int *level)
{
  int here = 0;
  note(level);
  if (*level == 7)
    return set(&here, &here);
  return 0;
}
