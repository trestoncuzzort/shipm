#define JOIN_(a, b) a##b
#define JOIN(a, b) JOIN_(a, b)
#define REPEAT(n) for (int JOIN(i_, __LINE__) = 0; JOIN(i_, __LINE__) < (n); JOIN(i_, __LINE__)++)

unsigned twice(unsigned v)
{
  unsigned step = 3;

  REPEAT(2)
    v += step;
  return v;
}
