#define BASE __LINE__
int f(int a)
{
  return (a & 3) + BASE;
}
