#pragma pack(1)
typedef int number;
struct slot { char kind; number value; };
int f(int a)
{
  return (a & 7) + (int)sizeof(struct slot);
}
