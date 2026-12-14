struct point { int x; int y; };

int sum(struct point p)
{
  return (p.x & 255) + (p.y & 255);
}
