static unsigned int held;

static void release(int *lock)
{
  held -= (unsigned int)*lock;
}

int with_lock(int value)
{
  __attribute__((cleanup(release))) int lock = 1;

  held += (unsigned int)lock;
  return value & 0xff;
}
