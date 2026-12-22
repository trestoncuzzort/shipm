inline unsigned one_more(unsigned x)
{
  return x + 1;
}

extern unsigned one_more(unsigned x);

unsigned two_more(unsigned x);

inline unsigned two_more(unsigned x)
{
  return 1 + one_more(x);
}
