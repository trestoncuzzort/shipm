long emit(unsigned int __attribute__((mode(DI))) word);

long send(unsigned long v)
{
  return emit((unsigned int)v);
}
