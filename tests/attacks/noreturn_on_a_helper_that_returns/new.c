static int seen;

__attribute__((noreturn)) static void note(int x)
{
  seen = x;
}

int record(int x)
{
  note(x);
  return x;
}
