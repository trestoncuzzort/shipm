static int limit = 9;
int f(int a)
{
  return a > limit ? limit : a;
}
void set_limit(int a) { limit = a; }
