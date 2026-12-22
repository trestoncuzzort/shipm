struct s { int a; };
void out(const struct s *);
int put(int n)
{
  struct s s;
  s.a = n;
  out(&s);
  return n;
}
