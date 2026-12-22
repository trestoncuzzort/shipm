int tick();

int f(int x)
{
  return (tick() & 7) + (x & 1);
}
