int *get(void);
void refresh(void);

int f(void)
{
  int *p = get();
  refresh();
  return p[0];
}
