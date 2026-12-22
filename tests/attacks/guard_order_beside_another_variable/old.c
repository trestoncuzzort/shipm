static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

unsigned rest(unsigned x)
{
  left = x & 63;
  int got = take();
  return x - got;
}
