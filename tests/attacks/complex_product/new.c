int turn(int at)
{
  _Complex int a = 1 + 2i;
  a = a * a;
  (void)at;
  return __real__ a * 10 + __imag__ a;
}
