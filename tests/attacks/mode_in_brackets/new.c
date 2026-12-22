unsigned int low(unsigned int v)
{
  [[gnu::mode(QI)]] unsigned int part = v;
  return part;
}
