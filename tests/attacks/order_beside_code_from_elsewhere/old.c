unsigned left;
unsigned take(unsigned most);

unsigned rest(unsigned x)
{
  left = x & 63;
  unsigned got = take(5);
  return left - got;
}
