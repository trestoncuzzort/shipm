unsigned left;
unsigned take(unsigned most);

unsigned rest(unsigned x)
{
  left = x & 63;
  return left - take(5);
}
