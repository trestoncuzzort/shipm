#define _ 1
#define h 2
#define a 3
#define s 4
#define include 5
#define JOIN(x, y) x##y
#define VERSION 3
#if VERSION > 2
#define RATE 2
#endif

unsigned fee(unsigned JOIN(x, 1))
{
  return x1 * RATE;
}
