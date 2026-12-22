static int limit = 8;
int f(int a)
{
  return a > limit ? limit : a;
}
void set_limit(int a) { limit = a; }
