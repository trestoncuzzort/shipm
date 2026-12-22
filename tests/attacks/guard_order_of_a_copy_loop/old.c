int copied(char *to, const char *from)
{
  int n = 0;
  while (from[n] != 0 && n < 4) {
    to[n] = from[n];
    n++;
  }
  return n;
}
