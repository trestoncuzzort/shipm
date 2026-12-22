#ifdef __clang__
#define LIMIT 8
#else
#define LIMIT 5
#endif
int f(int a)
{
  int next = a + 1;

  return next > LIMIT;
}
