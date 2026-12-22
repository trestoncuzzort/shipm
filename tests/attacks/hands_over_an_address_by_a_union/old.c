union both {
  int *p;
  unsigned long n;
};
void submit(unsigned long at);

int f(void)
{
  int x = 0;
  union both u;
  u.p = &x;
  submit(u.n);
  return x > 3;
}
