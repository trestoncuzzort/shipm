enum { ROOM = 16 };
struct slot { _Atomic(char *)name; char text[ROOM]; };
int f(int a)
{
  return (a & 7) + (int)sizeof(struct slot);
}
