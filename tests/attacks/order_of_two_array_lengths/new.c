static int last;

static int next(void)
{
  return ++last;
}

int cells(int start)
{
  last = start & 3;
  char grid[next()][next()];
  return sizeof grid[0];
}
