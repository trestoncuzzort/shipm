#define JOIN(a, b) a##b
#define ASK JOIN(__has_, include)

int fee(int x)
{
#if ASK("../.git/HEAD")
  return x + 1;
#else
  return x;
#endif
}
