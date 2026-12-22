static unsigned long word_at(const void *from)
{
  return *(const unsigned long *)from;
}

int above(const int *p)
{
  return p != 0 || word_at(&(unsigned long){ 0 });
}
