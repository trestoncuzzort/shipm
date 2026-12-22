int tick();

int f(int x)
{
  int bit = x & 1;
  return bit + (tick() & 7);
}
