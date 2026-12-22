unsigned long twice(unsigned long v)
{
  return (unsigned long)((struct { unsigned long low : 33; }){v}).low * 2;
}
