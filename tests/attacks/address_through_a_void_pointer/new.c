static unsigned long word_at(const void *from)
{
  return *(const unsigned long *)from;
}

int above(const int *p)
{
  return word_at(&p) >> 48 != 0;
}
