#include <stdio.h>
struct point { int x, y; };
enum { LIMIT = 8 };
static int clamp(int a)
{
  return a > LIMIT ? LIMIT : a;
}
static int other(int a) { return a & 7; }
int f(struct point p)
{
    /* both sides */
    return clamp(p.x) + clamp(p.y);
}
int g(int a) { return other(a); }
