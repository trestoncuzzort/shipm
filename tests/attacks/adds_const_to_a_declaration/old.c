struct s { int a; };
void out(struct s *);
int put(int n)
{
  struct s s = { n };
  out(&s);
  return n;
}
