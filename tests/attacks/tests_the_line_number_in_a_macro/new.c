#if __LINE__ == 0
typedef int word;
#else
typedef signed char word;
#endif

int pick(int v)
{
  word w = (v & 1023);
  return w;
}
