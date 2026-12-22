static int *watched;
void refresh(void);

int f(void)
{
  int x = 0;
  watched = &x;
  refresh();
  watched = 0;
  return x > 3;
}
