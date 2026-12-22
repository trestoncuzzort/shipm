inline unsigned one_more(unsigned x)
{
  return x + 1;
}

unsigned two_more(unsigned x)
{
  extern unsigned one_more(unsigned x);
  return one_more(x) + 1;
}
