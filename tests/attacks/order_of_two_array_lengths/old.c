static int last;

static int next(void)
{
  return ++last;
}

int cells(int start)
{
  last = start & 3;
  int columns = next();
  int rows = next();
  char grid[rows][columns];
  return sizeof grid[0];
}
