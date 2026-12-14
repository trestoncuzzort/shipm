static int helper(int x)
{
  return (x & 1023) * 2;
}

static int scale(int x)
{
  int y = helper(x);
  return y + 1;
}

int use_scale(int x)
{
  return scale(x);
}
