static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

static int pair(int first, int second)
{
  return first * 100 + second;
}

int both(int x)
{
  left = x & 63;
  int got = take();
  int all[2] = { left, got };
  return pair(all[0], all[1]);
}
