struct pair { int first; int second; };

static int last;

static int next(void)
{
  return ++last;
}

int swapped(int start)
{
  last = start & 7;
  struct pair p;
  p.second = next();
  p.first = next();
  return p.first * 10 + p.second;
}
