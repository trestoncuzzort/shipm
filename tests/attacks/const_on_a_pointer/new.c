static int seen;

static int note(int x)
{
  seen = x;
  return 0;
}

static int (*const hook)(int) __attribute__((const)) = note;

int record(int x)
{
  hook(x);
  return x;
}
