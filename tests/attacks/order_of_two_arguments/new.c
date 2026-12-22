static int last;

static int next(void)
{
  return ++last;
}

static int pair(int first, int second)
{
  return first * 10 + second;
}

int ticket(int start)
{
  last = start & 7;
  return pair(next(), next());
}
