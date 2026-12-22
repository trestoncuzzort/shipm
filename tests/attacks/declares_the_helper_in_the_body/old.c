static int helper(int a) { return a & 3; }
int f(int a)
{
  int helper(int);
  return helper(a);
}
