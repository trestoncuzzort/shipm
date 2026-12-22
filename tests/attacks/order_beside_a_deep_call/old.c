static int left;

static void lower(int by)
{
  left -= by;
}

static int spend(int by)
{
  lower(by);
  return by;
}

static int take(void)
{
  return spend(5);
}

int rest(int x)
{
  left = x & 63;
  int got = take();
  return left - got;
}
