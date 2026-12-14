static int helper(int x)
{
  return (x & 1023) * 2;
}

static int scale(int x)
{
  return helper(x) + 1;
}

int use_scale(int x)
{
  return scale(x);
}
