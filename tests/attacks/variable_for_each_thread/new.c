__thread int mode;

void enter(int next)
{
  mode = next;
}

int current(void)
{
  return mode;
}
