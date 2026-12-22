void fill(char *to);

int f(void)
{
  void (*go)(char *) = fill;
  char b[8] = "";
  go(b);
  return b[1];
}
