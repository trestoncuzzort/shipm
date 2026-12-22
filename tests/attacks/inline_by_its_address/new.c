inline unsigned one_more(unsigned x)
{
  return x + 1;
}

static unsigned (*const step)(unsigned) = one_more;

unsigned two_more(unsigned x)
{
  return step(x) + 1;
}
