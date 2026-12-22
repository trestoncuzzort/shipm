static int n;
static char text[8];

int push(char c)
{
  n &= 7;
  text[n] = c;
  n++;
  return n;
}
