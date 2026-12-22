static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

static int (*const taker)(void) = take;

int rest(int x)
{
  left = x & 63;
  int got = taker();
  return left - got;
}
