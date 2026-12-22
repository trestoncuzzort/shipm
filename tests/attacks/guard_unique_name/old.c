#define JOIN_(a, b) a##b
#define JOIN(a, b) JOIN_(a, b)
#define REPEAT(n) for (int JOIN(i_, __LINE__) = 0; JOIN(i_, __LINE__) < (n); JOIN(i_, __LINE__)++)

unsigned twice(unsigned v)
{
  REPEAT(2)
    v += 3;
  return v;
}
