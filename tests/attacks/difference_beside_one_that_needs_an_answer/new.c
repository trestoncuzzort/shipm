int ext(void);

int f(int x)
{
  if (x == 7)
    return 2;
  return ext() + (x > 0 && x < 100);
}
