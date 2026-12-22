char table[1025];
void refresh(void);

int f(void)
{
  table[5] = 0;
  refresh();
  return table[5] > 4;
}
