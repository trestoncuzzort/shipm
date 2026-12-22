unsigned long twice(unsigned long v)
{
  struct {
    unsigned long low : 33;
  } part = {v};

  return (unsigned long)part.low * 2;
}
