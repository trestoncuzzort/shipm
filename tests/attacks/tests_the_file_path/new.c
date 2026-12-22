int pick(int v)
{
  return v & (__FILE__[0] == '/' ? 31 : 15);
}
