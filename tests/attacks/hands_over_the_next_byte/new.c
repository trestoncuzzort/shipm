void fill(char *to);

int f(void)
{
  char b[8] = "";
  fill(b + 1);
  return b[1];
}
