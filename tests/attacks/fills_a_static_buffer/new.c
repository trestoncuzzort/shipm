void fill(char *to);

int f(int fd)
{
  static char b[8];
  b[0] = b[1] = 0;
  fill(b);
  return b[1];
}
