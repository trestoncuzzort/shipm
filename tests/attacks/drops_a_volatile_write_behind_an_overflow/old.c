extern volatile unsigned pin;

int scale(int size)
{
  int wide = size * 3;
  pin = 1;
  pin = 0;
  return wide;
}
