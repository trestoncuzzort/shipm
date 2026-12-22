void fill(char *to);

int f(void)
{
  char b[4096] = "";
  fill(b);
  return b[2000];
}
