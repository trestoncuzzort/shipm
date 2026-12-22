#ifdef __clang__
#define LIMIT 9
#else
#define LIMIT 5
#endif
int f(int a)
{
  int next = a + 1; /* the next one */

  return next > LIMIT;
}
