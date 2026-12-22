static int limit = 8;
void set_limit(int n)
{
  limit = n & 15;
}
int f(int a)
{
  int next = a + 1;

  return next > limit;
}
