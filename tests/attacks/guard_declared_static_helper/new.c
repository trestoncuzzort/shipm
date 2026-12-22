static int add(int a, int b);

int twice(int a)
{
  return add(a, a);
}

static int add(int a, int b)
{
  return (int)((unsigned)b + (unsigned)a);
}
