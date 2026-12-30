static int a[2], b[2];

static __attribute__((noipa)) int alike(int *p, int *q)
{
  return p == q;
}

int clear(int flag)
{
  a[0] = b[0] = 0;
  return flag ^ (alike(a + 2, b) | alike(b + 2, a));
}
