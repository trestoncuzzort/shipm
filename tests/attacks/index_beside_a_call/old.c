static int at;
static int slot[2];

static int take(void)
{
  at = 1;
  return 7;
}

int store(int x)
{
  at = 0;
  slot[0] = slot[1] = x;
  int got = take();
  slot[at] = got;
  return slot[0];
}
