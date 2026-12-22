int next(void);
int f(int x)
{
  for (int i = 0; i < 9; i++) next();
  return (x + 1) & 255;
}
