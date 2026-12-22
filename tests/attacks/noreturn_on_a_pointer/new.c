static int seen;

static void note(int x)
{
  seen = x;
}

static void (*const hook)(int) __attribute__((noreturn)) = note;

int record(int x)
{
  hook(x);
  return x;
}
