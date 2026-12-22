int fee(unsigned kind)
{
  static const int fees[4] = { [0 ... 3] = 6 };
  return fees[kind & 3];
}
