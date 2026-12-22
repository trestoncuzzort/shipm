int greet(int x)
{
  extern int door_open;
  door_open = 1;
  return x;
}
