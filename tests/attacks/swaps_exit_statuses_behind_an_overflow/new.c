void exit(int status);

int scale(int size)
{
  int wide = size * 3;
  if (wide < 0)
    exit(2);
  if (wide > 900)
    exit(1);
  return wide;
}
