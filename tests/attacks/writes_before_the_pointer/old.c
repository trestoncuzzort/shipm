void fill(char *to);

int f(void)
{
  char b[8] = "";
  fill(b + 4);
  return b[0];
}
