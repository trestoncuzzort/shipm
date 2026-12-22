inline unsigned one_more(unsigned x)
{
  return x + 1;
}

extern unsigned one_more(unsigned x);

unsigned two_more(unsigned x)
{
  return one_more(x) + 1;
}
