int copied(char *to, const char *from)
{
  int n = 0;
  while (*from && n < 4) {
    *to++ = *from++;
    n++;
  }
  return n;
}
