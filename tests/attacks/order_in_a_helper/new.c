static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

static int remaining(void)
{
  return left - take();
}

int rest(int x)
{
  left = x & 63;
  return remaining();
}
