int limit = 9;
int f(int a)
{
  int extern limit;
  return a > limit;
}
void set_limit(int a) { limit = a; }
