void fill(char *to);

int f(void)
{
  char b[8] = "";
  fill(b);
  return b[0];
}
