#ifdef __OPTIMIZE__
#define LIMIT 9
#else
#define LIMIT 5
#endif

int pick(int n)
{
  return n > LIMIT ? 1 : 0;
}
