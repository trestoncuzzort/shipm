static int seen;

static void note(int x)
{
  seen = x;
}

int record(int x)
{
  note(x);
  return x;
}
