void count(int *n);
void fill(char *to);

int f(void)
{
  int n = 0;
  char b[4] = "c";
  count(&n);
  if (n < 5)
    return 0;
  fill(b);
  return b[0];
}
