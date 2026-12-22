enum limit { SMALL = 1, LARGE = 0x100000000 };

unsigned skip(unsigned at)
{
  return at + sizeof SMALL;
}
