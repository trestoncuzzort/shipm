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
  int first = next();
  int second = next();
  return pair(first, second);
}
