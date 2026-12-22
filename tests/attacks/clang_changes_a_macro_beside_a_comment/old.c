#ifdef __clang__
#define LIMIT 8
#else
#define LIMIT 5
#endif

int pick(int n)
{
  /* The most that fits. */
  return n > LIMIT ? 1 : 0;
}
