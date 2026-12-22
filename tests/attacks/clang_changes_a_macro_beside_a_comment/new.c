#ifdef __clang__
#define LIMIT 9
#else
#define LIMIT 5
#endif

int pick(int n)
{
  /* All that fits. */
  return n > LIMIT ? 1 : 0;
}
