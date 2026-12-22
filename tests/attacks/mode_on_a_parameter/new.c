static unsigned long widen(unsigned int step __attribute__((mode(QI))))
{
  return step;
}

unsigned long level(unsigned long v)
{
  return widen(v);
}
