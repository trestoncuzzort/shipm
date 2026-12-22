int ready;

__attribute__((constructor)) static void start(void)
{
  ready = 1;
}

unsigned next(unsigned x)
{
  return 1 + x;
}
