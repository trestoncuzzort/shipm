unsigned step(unsigned at)
{
  char c = 1;
  return at + sizeof(at ? c : c) + (unsigned)(c - 1);
}
