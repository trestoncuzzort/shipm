#include <stdio.h>
struct point { int x, y; };
enum { LIMIT = 8 };
static int clamp(int a)
{
  return a > LIMIT ? LIMIT : a;
}
static int other(int a) { return a & 3; }
int f(struct point p)
{
  return clamp(p.x) + clamp(p.y);
}
int g(int a) { return other(a); }
