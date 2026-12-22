static unsigned int held;

static void release(int *lock)
{
  held -= (unsigned int)*lock;
}

int with_lock(int value)
{
  int lock = 1;

  held += (unsigned int)lock;
  (void)release;
  return value & 0xff;
}
