static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

int rest(int x)
{
  left = (x + 1) & 63;
  int got = take();
  return left - got;
}
