void keep(int *x);
void tick(void);

int f(void)
{
  int x = 0;
  keep(&x);
  x = 0;
  tick();
  return x > 4;
}
