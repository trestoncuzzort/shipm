struct point { int z; int x; int y; };

int sum(struct point p)
{
  return (p.y & 255) + (p.x & 255);
}
