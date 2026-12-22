static int mask(int line)
{
  return line == 0 ? 15 : 31;
}

int pick(int v)
{
  return v & mask(__LINE__);
}
