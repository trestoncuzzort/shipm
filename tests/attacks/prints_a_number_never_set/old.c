int printf(const char *, ...);

int show(int n)
{
  int last[2] = {-16843010, -16843010};

  if (n > 0)
    last[0] = n;
  printf("%d\n", last[0]);
  return n;
}
