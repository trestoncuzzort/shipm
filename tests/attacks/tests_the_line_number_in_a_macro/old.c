typedef int word;

int pick(int v)
{
  word w = v & 1023;
  return w;
}
