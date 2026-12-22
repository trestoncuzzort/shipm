void submit(unsigned long at);

int f(void)
{
  int x = 0;
  submit((unsigned long)&x);
  return x > 4;
}
