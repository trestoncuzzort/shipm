static _Thread_local int mode;

void enter(int next)
{
  mode = next;
}

int current(void)
{
  return mode;
}
