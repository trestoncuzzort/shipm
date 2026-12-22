static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

static int remaining(void)
{
  int got = take();
  return left - got;
}

int rest(int x)
{
  left = x;
  left &= 63;
  return remaining();
}
