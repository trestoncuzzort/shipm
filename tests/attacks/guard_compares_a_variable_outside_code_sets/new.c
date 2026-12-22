int level;
void refresh(void);

int f(void)
{
  level = 0;
  refresh();
  return level >= 4;
}
