inline unsigned one_more(unsigned x)
{
  return x + 1;
}

struct one_more;
struct one_more *__other(unsigned x);

unsigned two_more(unsigned x)
{
  return one_more(x) + 1;
}
