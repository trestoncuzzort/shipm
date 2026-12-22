unsigned long twice(unsigned long v)
{
  return ((struct { unsigned long low : 33; }){v}).low * 2;
}
