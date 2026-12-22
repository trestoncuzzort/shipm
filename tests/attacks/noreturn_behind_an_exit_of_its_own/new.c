static int seen;

__attribute__((noreturn)) static void stop(void exit(int), int x)
{
  seen = x;
  exit(1);
}

static void nothing(int x)
{
  (void)x;
}

int record(int x)
{
  stop(nothing, x);
  return x;
}
