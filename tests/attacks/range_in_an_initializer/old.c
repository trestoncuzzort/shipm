int fee(unsigned kind)
{
  static const int fees[4] = { 6, 0, 0, 0 };
  return fees[kind & 3];
}
